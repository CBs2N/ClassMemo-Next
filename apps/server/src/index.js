// 班级门户后端主入口
import express from 'express';
import cookieParser from 'cookie-parser';
import cors from 'cors';
import { fileURLToPath } from 'url';
import { dirname, resolve } from 'path';
import { createServer } from 'http';
import { WebSocketServer } from 'ws';
import crypto from 'crypto';
import fs from 'fs';
import { initDatabase, closeDatabase } from './db/init.js';

import { config } from './config.js';
import { hashPassword, verifyPassword } from './db/store.js';
import {
  generateAccessToken,
  generateRefreshToken,
  verifyAccessToken,
  refreshAccessToken,
  logout as jwtLogout,
  authMiddleware,
  optionalAuthMiddleware,
  requireRole,
  requireAdmin,
  requireSuperAdmin,
  extractToken,
} from './auth/jwt.js';

// 数据存储模块
import * as store from './db/store.js';
import * as core from './services/core.js';
import { responseDtoMiddleware } from './http/dto.js';
import { registerApiExtensions } from './routes/extensions.js';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);

// ===== 鉴权小工具 =====
function isAdminUser(user) {
  return (user?.roleLevel ?? 0) >= 2;
}

function deny(res, status, message) {
  return res.status(status).json({
    error: message,
    code: status === 404 ? 'NOT_FOUND' : status === 429 ? 'TOO_MANY_REQUESTS' : 'FORBIDDEN',
  });
}

/** 记录不存在 → 404；非本人且非管理员 → 403；通过 → null */
function guardOwner(res, record, ownerFields, user) {
  if (!record) return deny(res, 404, '记录不存在');
  if (isAdminUser(user)) return null;
  const ids = [].concat(ownerFields).map((field) => record[field]);
  if (!ids.includes(user?.userId)) return deny(res, 403, '只能操作自己创建的内容');
  return null;
}

function clientIp(req) {
  return String(req.headers['x-forwarded-for'] || req.socket?.remoteAddress || '').split(',')[0].trim();
}

function writeLog(req, module, action, detail = '') {
  const user = req.user || {};
  try {
    store.addAdminLog(user.userId ?? 0, user.username || '', module, action, detail, clientIp(req));
  } catch (error) {
    console.error('写审计日志失败:', error.message);
  }
}

// ===== 登录失败退避（按账号，不按 IP：同学常共享 NAT 出口） =====
const loginFailures = new Map();

function loginGate(username) {
  const state = loginFailures.get(username);
  if (!state) return null;
  const now = Date.now();
  if (state.until && now < state.until) {
    return { retryAfter: Math.ceil((state.until - now) / 1000), locked: true };
  }
  if (now - state.first > config.LOGIN_FAIL_WINDOW) {
    loginFailures.delete(username);
    return null;
  }
  const wait = state.count * 500 - (now - state.last);
  if (wait > 0) return { retryAfter: Math.max(Math.ceil(wait / 1000), 1), locked: false };
  return null;
}

function noteLoginFailure(username) {
  const now = Date.now();
  const state = loginFailures.get(username);
  if (!state || now - state.first > config.LOGIN_FAIL_WINDOW) {
    loginFailures.set(username, { first: now, last: now, count: 1, until: 0 });
    return;
  }
  state.count += 1;
  state.last = now;
  if (state.count >= config.LOGIN_MAX_PER_ACCOUNT) {
    state.until = now + config.LOGIN_LOCK_MS;
  }
}

function clearLoginFailures(username) {
  loginFailures.delete(username);
}

const app = express();
const server = createServer(app);

// 初始化数据库
await initDatabase();

// 中间件
app.use((req, res, next) => {
  res.set('X-Content-Type-Options', 'nosniff');
  res.set('X-Frame-Options', 'SAMEORIGIN');
  res.set('Referrer-Policy', 'no-referrer');
  res.set('Permissions-Policy', 'camera=(), microphone=(), geolocation=()');
  next();
});
app.use(cors({
  origin: (origin, callback) => {
    if (!origin || config.CORS_ORIGINS.includes('*') || config.CORS_ORIGINS.includes(origin)) {
      return callback(null, true);
    }
    callback(null, false);
  },
  credentials: true,
}));
app.use(express.json({ limit: '2mb' }));
app.use(express.urlencoded({ extended: true, limit: '2mb' }));
app.use(cookieParser());
app.use(responseDtoMiddleware);

// 静态文件
const webDist = resolve(__dirname, '../../web/dist');
const downloadsDir = resolve(dirname(config.DB_PATH), 'downloads');
fs.mkdirSync(config.UPLOAD_DIR, { recursive: true });
fs.mkdirSync(downloadsDir, { recursive: true });
// 用户上传目录：禁止被当作同源脚本执行（防 SVG/HTML 型 XSS），但图片仍可内联显示
app.use(
  '/uploads',
  (req, res, next) => {
    res.set('Content-Security-Policy', "default-src 'none'; sandbox");
    res.set('Cache-Control', 'private, max-age=3600');
    res.set('X-Robots-Tag', 'noindex, nofollow');
    next();
  },
  express.static(config.UPLOAD_DIR)
);
app.use('/downloads', express.static(downloadsDir));
app.use(express.static(resolve(__dirname, '../public')));
app.use(express.static(webDist));

// 上传配置（扩展名白名单统一走 core.makeUpload）
const upload = core.makeUpload();

// 请求日志
app.use((req, res, next) => {
  const start = Date.now();
  res.on('finish', () => {
    const duration = Date.now() - start;
    if (req.path.startsWith('/api/') && duration > 100) {
      console.log(`[${req.method}] ${req.path} - ${res.statusCode} (${duration}ms)`);
    }
  });
  next();
});

const websocketClients = new Set();
const wss = new WebSocketServer({ server, path: '/ws' });
wss.on('connection', (socket) => {
  websocketClients.add(socket);
  socket.send(JSON.stringify({ type: 'connected', timestamp: new Date().toISOString() }));
  socket.on('close', () => websocketClients.delete(socket));
  socket.on('error', () => websocketClients.delete(socket));
});

export function broadcastUpdate(type, payload) {
  const message = JSON.stringify({ type, payload, timestamp: new Date().toISOString() });
  for (const socket of websocketClients) {
    if (socket.readyState === 1) socket.send(message);
  }
}

// 注册扩展 API；必须早于原有占位路由
registerApiExtensions(app);

// ========== 健康检查 ==========
app.get('/api/health', (req, res) => {
  res.json({
    status: 'ok',
    version: config.VERSION,
    timestamp: new Date().toISOString(),
  });
});

// ========== 版本信息 ==========
app.get('/api/version', (req, res) => {
  res.json({
    version: config.VERSION,
    name: '班级门户',
    description: '高一(11)班 在线平台',
  });
});

// ========== 认证 API ==========

// 登录
app.post('/api/login', async (req, res) => {
  try {
    const { username, password, remember = false } = req.body;

    if (!username || !password) {
      return res.status(400).json({ error: '请输入账号和密码' });
    }

    const account = String(username).trim().toLowerCase();
    const blocked = loginGate(account);
    if (blocked) {
      res.set('Retry-After', String(blocked.retryAfter));
      return res.status(429).json({
        error: blocked.locked
          ? '失败次数过多，该账号已被暂时锁定，请稍后再试'
          : '操作过于频繁，请稍后再试',
        retryAfter: blocked.retryAfter,
        code: 'TOO_MANY_REQUESTS',
      });
    }

    const user = store.getUserByUsername(account);
    if (!user || !verifyPassword(password, user.password_hash)) {
      noteLoginFailure(account);
      return res.status(401).json({ error: '账号或密码错误' });
    }
    clearLoginFailures(account);

    // 生成 token 对
    const accessToken = generateAccessToken(user);
    const refreshToken = await generateRefreshToken(user, remember);

    // 更新最后登录时间
    store.updateUser(user.id, { last_seen_at: new Date().toLocaleString('zh-CN', { hour12: false }) });
    try {
      store.addAdminLog(user.id, user.username, 'auth', 'login', '登录成功', clientIp(req));
    } catch (logError) {
      console.error('写登录日志失败:', logError.message);
    }

    // 设置 cookie（可选，前端用 localStorage）
    res.cookie('access_token', accessToken, {
      httpOnly: true,
      maxAge: remember ? 7 * 24 * 60 * 60 * 1000 : 24 * 60 * 60 * 1000,
      sameSite: 'lax',
      secure: false, // 本地开发用 http
    });
    res.cookie('refresh_token', refreshToken, {
      httpOnly: true,
      maxAge: remember ? 7 * 24 * 60 * 60 * 1000 : 24 * 60 * 60 * 1000,
      sameSite: 'lax',
      secure: false,
    });

    const userInfo = {
      id: user.id,
      username: user.username,
      displayName: user.display_name,
      roleLevel: user.role_level,
      position: user.position,
      position2: user.position2,
      gender: user.gender,
      signature: user.signature,
      birthday: user.birthday,
      avatar: user.avatar,
      online: !!user.online,
      lastSeenAt: user.last_seen_at,
      createdAt: user.created_at,
      showSignature: !!user.show_signature,
      showBirthday: !!user.show_birthday,
      anonCode: user.anon_code,
    };

    res.json({
      token: accessToken,
      refreshToken,
      user: userInfo,
    });
  } catch (error) {
    console.error('登录错误:', error);
    res.status(500).json({ error: '登录失败，请重试' });
  }
});

// 刷新 token
app.post('/api/auth/refresh', async (req, res) => {
  try {
    const refreshToken = req.body.refreshToken || req.cookies.refresh_token;
    if (!refreshToken) {
      return res.status(401).json({ error: '未提供刷新令牌' });
    }

    const result = await refreshAccessToken(refreshToken);
    if (!result) {
      return res.status(401).json({ error: '刷新令牌无效或已过期，请重新登录' });
    }

    // 设置新 cookie
    res.cookie('access_token', result.token, {
      httpOnly: true,
      maxAge: 7 * 24 * 60 * 60 * 1000,
      sameSite: 'lax',
      secure: false,
    });
    res.cookie('refresh_token', result.refreshToken, {
      httpOnly: true,
      maxAge: 7 * 24 * 60 * 60 * 1000,
      sameSite: 'lax',
      secure: false,
    });

    res.json(result);
  } catch (error) {
    console.error('刷新 token 错误:', error);
    res.status(500).json({ error: '刷新失败' });
  }
});

// 获取当前用户信息
app.get('/api/me', authMiddleware, (req, res) => {
  const user = store.getUserById(req.user.userId);
  if (!user) {
    return res.status(404).json({ error: '用户不存在' });
  }

  res.json({
    user: {
      id: user.id,
      username: user.username,
      displayName: user.display_name,
      roleLevel: user.role_level,
      position: user.position,
      position2: user.position2,
      gender: user.gender,
      signature: user.signature,
      birthday: user.birthday,
      avatar: user.avatar,
      online: !!user.online,
      lastSeenAt: user.last_seen_at,
      createdAt: user.created_at,
      showSignature: !!user.show_signature,
      showBirthday: !!user.show_birthday,
      anonCode: user.anon_code,
    },
  });
});

// 登出
app.post('/api/logout', authMiddleware, (req, res) => {
  const refreshToken = req.body.refreshToken || req.cookies.refresh_token;
  if (refreshToken) {
    jwtLogout(refreshToken);
  }
  res.clearCookie('access_token');
  res.clearCookie('refresh_token');
  res.json({ ok: true });
});

// 修改密码
app.post('/api/change-password', authMiddleware, (req, res) => {
  try {
    const { oldPassword, newPassword } = req.body;
    if (!oldPassword || !newPassword) {
      return res.status(400).json({ error: '请输入旧密码和新密码' });
    }
    if (newPassword.length < 6) {
      return res.status(400).json({ error: '新密码至少 6 位' });
    }

    const user = store.getUserById(req.user.userId);
    if (!user || !verifyPassword(oldPassword, user.password_hash)) {
      return res.status(401).json({ error: '旧密码错误' });
    }

    store.updateUser(user.id, { password_hash: hashPassword(newPassword) });
    // 撤销所有 refresh token，强制重新登录
    store.revokeAllUserRefreshTokens(user.id);

    res.json({ ok: true });
  } catch (error) {
    console.error('修改密码错误:', error);
    res.status(500).json({ error: '修改失败' });
  }
});

// 更新个人资料

// 获取职位列表

// ========== 课程表 API ==========
app.get('/api/timetable', authMiddleware, (req, res) => {
  const timetable = store.getTimetable();
  const swaps = store.getSwaps();
  res.json({ timetable, swaps });
});


app.get('/api/timetable/swaps', authMiddleware, (req, res) => {
  res.json({ swaps: store.getSwaps() });
});

app.post('/api/timetable/swaps', authMiddleware, (req, res) => {
  const { entryAId, entryBId, mode, weekStart } = req.body;
  const swap = store.createSwap(entryAId, entryBId, mode, weekStart, req.user.userId);
  res.json({ swap });
});

app.delete('/api/timetable/swaps/:id', authMiddleware, (req, res) => {
  store.deleteSwap(parseInt(req.params.id));
  res.json({ ok: true });
});

app.get('/api/holidays', authMiddleware, (req, res) => {
  res.json({ holidays: store.getHolidays() });
});

app.post('/api/holidays/sync', requireAdmin, (req, res) => {
  const { year } = req.body;
  // 简化：返回预设节假日
  const holidays = [
    { date: `${year}-01-01`, name: '元旦', isWorkday: 0 },
    { date: `${year}-02-10`, name: '春节', isWorkday: 0 },
    { date: `${year}-04-04`, name: '清明节', isWorkday: 0 },
    { date: `${year}-05-01`, name: '劳动节', isWorkday: 0 },
    { date: `${year}-06-10`, name: '端午节', isWorkday: 0 },
    { date: `${year}-09-17`, name: '中秋节', isWorkday: 0 },
    { date: `${year}-10-01`, name: '国庆节', isWorkday: 0 },
  ];
  store.saveHolidays(holidays);
  res.json({ holidays });
});

app.put('/api/holidays', requireAdmin, (req, res) => {
  const { holidays } = req.body;
  store.saveHolidays(holidays);
  res.json({ holidays: store.getHolidays() });
});

app.get('/api/holidays/preset', authMiddleware, (req, res) => {
  const { year } = req.query;
  // 返回预设节假日
  const holidays = [
    { date: `${year}-01-01`, name: '元旦', isWorkday: 0 },
    { date: `${year}-02-10`, name: '春节', isWorkday: 0 },
    { date: `${year}-04-04`, name: '清明节', isWorkday: 0 },
    { date: `${year}-05-01`, name: '劳动节', isWorkday: 0 },
    { date: `${year}-06-10`, name: '端午节', isWorkday: 0 },
    { date: `${year}-09-17`, name: '中秋节', isWorkday: 0 },
    { date: `${year}-10-01`, name: '国庆节', isWorkday: 0 },
  ];
  res.json({ holidays });
});

app.get('/api/timetable/state', authMiddleware, (req, res) => {
  res.json(store.getCurrentCourseState());
});

// ========== 备忘录/作业 API ==========


app.post('/api/memo', authMiddleware, (req, res) => {
  const { date, subject, content } = req.body;
  if (!date || !subject) return res.status(400).json({ error: '缺少参数' });
  const memo = store.saveMemo(date, subject, content);
  res.json({ memo });
});

app.put('/api/memo', authMiddleware, (req, res) => {
  const { date, subject, content } = req.body;
  if (!date || !subject) return res.status(400).json({ error: '缺少参数' });
  const memo = store.saveMemo(date, subject, content);
  res.json({ memo });
});

app.post('/api/homework-done', authMiddleware, (req, res) => {
  const { date, subject, done, items, longId } = req.body;
  if (longId !== undefined) {
    store.toggleLongHomeworkDone(longId, req.user.userId, done);
  } else {
    store.toggleHomeworkDone(date, subject, done, items || []);
  }
  res.json({ ok: true });
});

app.get('/api/override', authMiddleware, (req, res) => {
  res.json(store.getOverride() || { date: null, days: 0 });
});

app.put('/api/override', authMiddleware, (req, res) => {
  const { date, days } = req.body;
  const override = store.setOverride(date, days);
  res.json(override || { date: null, days: 0 });
});

app.get('/api/memo-history', authMiddleware, (req, res) => {
  const { date, subject } = req.query;
  if (!date || !subject) return res.status(400).json({ error: '缺少参数' });
  const history = store.getMemoHistory(date, subject);
  res.json({ history });
});

app.post('/api/memo-history/restore', authMiddleware, (req, res) => {
  const { date, subject, index } = req.body;
  if (!date || !subject) return res.status(400).json({ error: '缺少参数' });

  const history = store.getMemoHistory(date, subject);
  const target = history[Number(index) || 0];
  if (!target) return deny(res, 404, '历史版本不存在');

  const memo = store.saveMemo(date, subject, target.content, target.html_legacy ?? null);
  writeLog(req, 'memo', 'restore', `${date}/${subject}`);
  res.json({ ok: true, memo });
});

app.get('/api/long-homeworks', authMiddleware, (req, res) => {
  res.json({ longHomeworks: store.getLongHomeworks() });
});

app.post('/api/long-homeworks', authMiddleware, (req, res) => {
  const { subject, content, due } = req.body;
  const hw = store.createLongHomework(subject, content, due, req.user.userId);
  res.json({ longHomework: hw });
});

app.delete('/api/long-homeworks/:id', authMiddleware, (req, res) => {
  const id = parseInt(req.params.id, 10);
  const homework = store.getLongHomeworkById(id);
  if (guardOwner(res, homework, ['created_by', 'createdBy'], req.user)) return;
  store.deleteLongHomework(id);
  writeLog(req, 'homework', 'delete-long', `#${id}`);
  res.json({ ok: true });
});

app.post('/api/attachments', authMiddleware, upload.single('file'), (req, res) => {
  if (!req.file) return res.status(400).json({ error: '未上传文件' });

  const { date, subject } = req.body;
  if (!date || !subject) return res.status(400).json({ error: '缺少日期或科目' });

  const attachment = {
    id: crypto.randomUUID(),
    date,
    subject,
    // multer 用 latin1 解析文件名，中文需转回 utf8
    name: Buffer.from(req.file.originalname, 'latin1').toString('utf8'),
    type: req.file.mimetype.startsWith('image/') ? 'image' : 'document',
    size: req.file.size,
    url: `/uploads/${req.file.filename}`,
    uploadedAt: new Date().toLocaleString('zh-CN', { hour12: false }),
  };

  store.saveAttachment(attachment);
  res.json({ attachment });
});

app.delete('/api/attachments/:date/:subject/:id', authMiddleware, (req, res) => {
  store.deleteAttachment(req.params.id);
  res.json({ ok: true });
});

app.patch('/api/attachments/:date/:subject/:id', authMiddleware, (req, res) => {
  const { expiresAt } = req.body;
  store.updateAttachmentExpiry(req.params.id, expiresAt);
  res.json({ ok: true });
});

// ========== 消息中心 API ==========
app.get('/api/messages', authMiddleware, (req, res) => {
  const threads = store.getMessageThreads(req.user.userId);
  res.json({ threads });
});

app.get('/api/messages/thread/:threadId', authMiddleware, (req, res) => {
  const messages = store.getThreadMessages(req.params.threadId);
  res.json({ messages, otherName: '', canReveal: false, blocked: false, blockedMe: false });
});

app.post('/api/messages/thread/:threadId', authMiddleware, (req, res) => {
  const { text } = req.body;
  const message = store.sendMessage(req.params.threadId, req.user.userId, req.user.username, text, false);
  res.json({ message });
});

app.post('/api/messages', authMiddleware, (req, res) => {
  const { to, text, anonymous } = req.body;
  // 简化：创建或获取线程
  const threadId = store.createThread([req.user.userId, to], anonymous);
  const message = store.sendMessage(threadId, req.user.userId, req.user.username, text, anonymous);
  res.json({ thread: threadId, message });
});

app.delete('/api/messages/thread/:threadId', authMiddleware, (req, res) => {
  try {
    const removed = store.deleteThread(req.params.threadId, req.user.userId);
    if (!removed) return deny(res, 404, '会话不存在');
    writeLog(req, 'messages', 'delete-thread', String(req.params.threadId));
    res.json({ ok: true });
  } catch (error) {
    return deny(res, 403, error.message);
  }
});

app.post('/api/messages/block', authMiddleware, (req, res) => {
  const threadId = String(req.body.thread || '').trim();
  if (!threadId) return res.status(400).json({ error: '缺少会话标识' });
  const key = `blocks:${req.user.userId}`;
  const blocked = new Set(store.getSetting(key) || []);
  if (req.body.blocked) blocked.add(threadId);
  else blocked.delete(threadId);
  store.setSetting(key, [...blocked]);
  res.json({ ok: true, blocked: blocked.has(threadId) });
});


app.post('/api/messages/thread/:threadId/reveal', authMiddleware, (req, res) => {
  const thread = store.getMessageThread(req.params.threadId);
  if (!thread) return deny(res, 404, '会话不存在');

  const participants = JSON.parse(thread.participant_ids || '[]');
  if (!participants.includes(req.user.userId)) return deny(res, 403, '无权查看该会话');
  if (!isAdminUser(req.user)) return deny(res, 403, '仅管理员可揭晓匿名身份');

  const otherId = participants.find((id) => id !== req.user.userId);
  const other = store.getUserById(otherId);
  if (!other) return deny(res, 404, '对方账号不存在');

  writeLog(req, 'messages', 'reveal', String(req.params.threadId));
  res.json({ name: other.display_name, userId: otherId });
});




app.get('/api/users/search', authMiddleware, (req, res) => {
  const { q } = req.query;
  const users = store.getAllUsers().filter(u =>
    u.username.includes(q) || u.display_name.includes(q)
  ).slice(0, 20).map(u => ({
    id: u.id,
    name: u.display_name,
    nickname: u.nickname || '',
    position: u.position,
    isFriend: true,
    blockedMe: false,
  }));
  res.json({ users });
});

app.get('/api/users/:userId/profile', authMiddleware, (req, res) => {
  const user = store.getUserById(parseInt(req.params.userId));
  if (!user) return res.status(404).json({ error: '用户不存在' });
  res.json({
    profile: {
      id: user.id,
      name: user.display_name,
      nickname: user.nickname || '',
      position: user.position,
      position2: user.position2,
      gender: user.gender,
      signature: user.signature,
      birthday: user.birthday,
      avatar: user.avatar,
      online: !!user.online,
      lastSeenAt: user.last_seen_at,
      mutual: true,
      isFriend: true,
      self: user.id === req.user.userId,
      signatureHidden: !user.show_signature,
      birthdayHidden: !user.show_birthday,
      hasBirthday: !!user.birthday,
    },
  });
});

app.get('/api/messages/contacts', authMiddleware, (req, res) => {
  const users = store.getAllUsers().filter(u => u.id !== req.user.userId).map(u => ({
    id: u.id,
    name: u.display_name,
    position: u.position,
  }));
  res.json({ users });
});

// ========== 留言墙 API ==========
app.get('/api/wall', authMiddleware, (req, res) => {
  res.json({ messages: store.getWallPosts() });
});

app.get('/api/wall/:id', authMiddleware, (req, res) => {
  const post = store.getWallPost(parseInt(req.params.id));
  if (!post) return res.status(404).json({ error: '不存在' });
  res.json({ post, replies: post.replies || [], replyCount: post.replies?.length || 0 });
});

app.post('/api/wall', authMiddleware, (req, res) => {
  const { content, anonymous, device } = req.body;
  const post = store.createWallPost(req.user.userId, req.user.username, content, anonymous, [], device);
  res.json({ post });
});

app.delete('/api/wall/:id', authMiddleware, (req, res) => {
  const id = parseInt(req.params.id, 10);
  const post = store.getWallPost(id);
  if (guardOwner(res, post, ['author_id', 'authorId'], req.user)) return;
  store.deleteWallPost(id);
  writeLog(req, 'wall', 'delete-post', `#${id}`);
  res.json({ ok: true });
});

app.post('/api/wall/:postId/replies', authMiddleware, (req, res) => {
  const { content, anonymous, device } = req.body;
  const reply = store.createWallReply(parseInt(req.params.postId), req.user.userId, req.user.username, content, anonymous, [], device);
  res.json({ reply });
});

app.delete('/api/wall/:postId/replies/:replyId', authMiddleware, (req, res) => {
  const replyId = parseInt(req.params.replyId, 10);
  const reply = store.getWallReply(replyId);
  if (guardOwner(res, reply, ['author_id', 'authorId'], req.user)) return;
  store.deleteWallReply(parseInt(req.params.postId, 10), replyId);
  writeLog(req, 'wall', 'delete-reply', `#${replyId}`);
  res.json({ ok: true });
});

// ========== 公告 API ==========
app.get('/api/announcements', authMiddleware, (req, res) => {
  res.json({ announcements: store.getAnnouncements() });
});

app.post('/api/announcements', requireAdmin, (req, res) => {
  const { title, content, expiresAt, level } = req.body;
  const announcement = store.createAnnouncement(title, content, expiresAt, level, req.user.userId);
  res.json({ announcement });
});

app.delete('/api/announcements/:id', requireAdmin, (req, res) => {
  store.deleteAnnouncement(parseInt(req.params.id));
  res.json({ ok: true });
});

// ========== 生日 API ==========
app.get('/api/birthday', authMiddleware, (req, res) => {
  res.json({ users: store.getBirthdayUsers() });
});

app.post('/api/birthday/wish', authMiddleware, (req, res) => {
  const { text } = req.body;
  const wish = store.addBirthdayWish(req.user.userId, text, false);
  res.json({ wish });
});

app.delete('/api/birthday/wish', authMiddleware, (req, res) => {
  store.deleteBirthdayWish(req.user.userId);
  res.json({ ok: true });
});

// ========== 值日 API ==========
app.get('/api/duty', authMiddleware, (req, res) => {
  res.json(store.getDutySchedule());
});

app.put('/api/duty', requireAdmin, (req, res) => {
  const { entries } = req.body;
  res.json(store.saveDutySchedule(entries));
});

// ========== 班费/财务 API ==========
app.get('/api/funds', authMiddleware, (req, res) => {
  const records = store.getFundRecords();
  const summary = {
    totalIncome: records.filter(r => r.type === 'income').reduce((sum, r) => sum + r.amount, 0),
    totalExpense: records.filter(r => r.type === 'expense').reduce((sum, r) => sum + r.amount, 0),
    balance: 0,
    byCategory: {},
    byMonth: {},
  };
  summary.balance = summary.totalIncome - summary.totalExpense;
  res.json({ records, summary });
});

app.post('/api/funds', requireRole(1), (req, res) => {
  const { date, type, amount, desc } = req.body;
  const record = store.createFundRecord(date, type, amount, desc, req.user.userId);
  writeLog(req, 'funds', 'create', `${type} ${amount}`);
  res.json({ record });
});

app.delete('/api/funds/:id', requireRole(1), (req, res) => {
  const id = parseInt(req.params.id, 10);
  const record = store.getFundRecord(id);
  if (guardOwner(res, record, ['created_by', 'createdBy'], req.user)) return;
  store.deleteFundRecord(id);
  writeLog(req, 'funds', 'delete', `#${id}`);
  res.json({ ok: true });
});

app.get('/api/finance', authMiddleware, (req, res) => {
  const records = store.getFinanceRecords();
  const summary = {
    totalIncome: records.filter(r => r.type === 'income').reduce((sum, r) => sum + r.amount, 0),
    totalExpense: records.filter(r => r.type === 'expense').reduce((sum, r) => sum + r.amount, 0),
    balance: 0,
    byCategory: {},
    byMonth: {},
  };
  summary.balance = summary.totalIncome - summary.totalExpense;
  res.json({ records, summary });
});

app.post('/api/finance', requireRole(1), (req, res) => {
  const { date, type, amount, desc } = req.body;
  const record = store.createFinanceRecord(date, type, amount, desc, req.user.userId);
  writeLog(req, 'finance', 'create', `${type} ${amount}`);
  res.json({ record });
});

app.delete('/api/finance/:id', requireRole(1), (req, res) => {
  const id = parseInt(req.params.id, 10);
  const record = store.getFinanceRecord(id);
  if (guardOwner(res, record, ['created_by', 'createdBy'], req.user)) return;
  store.deleteFinanceRecord(id);
  writeLog(req, 'finance', 'delete', `#${id}`);
  res.json({ ok: true });
});

// ========== 投票 API ==========
app.get('/api/vote', authMiddleware, (req, res) => {
  res.json({ votes: store.getVotes() });
});


app.post('/api/vote/:id', authMiddleware, (req, res) => {
  const { optionIds } = req.body;
  store.vote(parseInt(req.params.id), req.user.userId, optionIds);
  res.json({ ok: true });
});

// ========== 活动接龙 API ==========


app.post('/api/activities/:id/leave', authMiddleware, (req, res) => {
  store.leaveActivity(parseInt(req.params.id), req.user.userId);
  res.json({ ok: true });
});

// ========== 班级日历 API ==========
app.get('/api/calendar', authMiddleware, (req, res) => {
  res.json({ events: store.getCalendarEvents() });
});

app.post('/api/calendar', requireAdmin, (req, res) => {
  const event = store.createCalendarEvent(req.body);
  res.json({ event });
});


app.delete('/api/calendar/:id', requireAdmin, (req, res) => {
  store.deleteCalendarEvent(parseInt(req.params.id));
  res.json({ ok: true });
});

// ========== 倒计时 API ==========
app.get('/api/countdown', authMiddleware, (req, res) => {
  res.json({ countdowns: store.getCountdowns() });
});

app.post('/api/countdown', authMiddleware, (req, res) => {
  const { title, targetDate, color } = req.body;
  const countdown = store.createCountdown(title, targetDate, color, req.user.userId);
  res.json({ countdown });
});


app.delete('/api/countdown/:id', authMiddleware, (req, res) => {
  const id = parseInt(req.params.id, 10);
  const countdown = store.getCountdown(id);
  if (guardOwner(res, countdown, ['created_by', 'createdBy'], req.user)) return;
  store.deleteCountdown(id);
  res.json({ ok: true });
});

// ========== AI 对话历史（实时问答与上下文预览由 extensions 提供） ==========
app.get('/api/ai-chat', authMiddleware, (req, res) => {
  const chats = store.getAIChats(req.user.userId);
  res.json({ chats });
});

app.post('/api/ai-chat', authMiddleware, (req, res) => {
  const { id, messages } = req.body;
  store.saveAIChat(id, req.user.userId, messages);
  res.json({ ok: true });
});

// ========== 后台管理 API ==========
app.get('/api/admin/users', requireAdmin, (req, res) => {
  const users = store.getAllUsers().map(u => ({
    id: u.id,
    username: u.username,
    displayName: u.display_name,
    roleLevel: u.role_level,
    position: u.position,
    position2: u.position2,
    gender: u.gender,
    online: !!u.online,
    lastSeenAt: u.last_seen_at,
    createdAt: u.created_at,
  }));
  res.json({ users });
});

app.delete('/api/admin/users/:userId', requireSuperAdmin, (req, res) => {
  const userId = parseInt(req.params.userId, 10);
  if (userId === req.user.userId) return res.status(400).json({ error: '不能删除自己' });
  try {
    store.deleteUser(userId);
    writeLog(req, 'admin', 'delete-user', `#${userId}`);
    res.json({ ok: true });
  } catch (error) {
    res.status(409).json({ error: '该用户仍有关联数据（消息/作业/日志），请先转移或清理' });
  }
});

app.post('/api/admin/reset-user', requireSuperAdmin, (req, res) => {
  const { userId } = req.body;
  const user = store.getUserById(userId);
  if (user) {
    store.updateUser(userId, { password_hash: hashPassword(require('crypto').randomBytes(8).toString('hex')), first_login: 1 });
    store.revokeAllUserRefreshTokens(userId);
    writeLog(req, 'admin', 'reset-password', `#${userId}`);
  }
  res.json({ ok: true });
});

app.post('/api/admin/create-user', requireSuperAdmin, (req, res) => {
  const { username, password, roleLevel, position, position2 } = req.body;
  const user = store.createUser({ username, password, displayName: username, roleLevel, position, position2 });
  writeLog(req, 'admin', 'create-user', String(username));
  res.json({ user });
});

app.post('/api/admin/set-role', requireSuperAdmin, (req, res) => {
  const { userId, roleLevel } = req.body;
  if (Number(userId) === req.user.userId && Number(roleLevel) < 3) {
    return res.status(400).json({ error: '不能降低自己的权限' });
  }
  store.updateUser(userId, { role_level: roleLevel });
  writeLog(req, 'admin', 'set-role', `#${userId} → ${roleLevel}`);
  res.json({ ok: true });
});

app.post('/api/admin/set-gender', requireAdmin, (req, res) => {
  const { userId, gender } = req.body;
  store.updateUser(userId, { gender });
  res.json({ ok: true });
});



app.get('/api/admin/logs', requireAdmin, (req, res) => {
  const { limit = 300 } = req.query;
  res.json({ logs: store.getAdminLogs(parseInt(limit)) });
});

















// ========== 设置 API (桌面端) ==========


// ========== 404 处理 ==========
app.use((req, res) => {
  if (req.path.startsWith('/api/')) {
    return res.status(404).json({ error: '接口不存在' });
  }
  // SPA 回退
  const webIndex = resolve(webDist, 'index.html');
  const publicIndex = resolve(__dirname, '../public/index.html');
  if (fs.existsSync(webIndex)) return res.sendFile(webIndex);
  if (fs.existsSync(publicIndex)) return res.sendFile(publicIndex);
  return res.status(404).json({ error: '页面不存在' });
});

// ========== 错误处理 ==========
app.use((err, req, res, next) => {
  console.error('服务器错误:', err);
  res.status(500).json({ error: '服务器内部错误' });
});

// ========== 启动服务器 ==========
server.listen(config.PORT, () => {
  console.log(`🚀 班级门户后端服务启动成功`);
  console.log(`📡 监听端口: http://localhost:${config.PORT}`);
  console.log(`📦 版本: ${config.VERSION}`);
  console.log(`🔐 JWT 认证: 启用`);
  console.log(`💾 数据库: ${config.DB_PATH} (node:sqlite, WAL)`);
});

// 优雅关闭：先停监听，再 checkpoint 关库，超时兜底
function shutdown(signal) {
  console.log(`收到 ${signal}，正在关闭...`);
  server.close(() => {
    closeDatabase();
    console.log('服务器已关闭');
    process.exit(0);
  });
  setTimeout(() => {
    closeDatabase();
    process.exit(0);
  }, 3000).unref();
}

process.on('SIGTERM', () => shutdown('SIGTERM'));
process.on('SIGINT', () => shutdown('SIGINT'));

export { app, server };