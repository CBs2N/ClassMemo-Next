import fs from 'fs';
import crypto from 'crypto';
import multer from 'multer';
import { basename, dirname, extname, join, resolve } from 'path';
import { config } from '../config.js';
import * as store from '../db/store.js';
import { hashPassword } from '../db/store.js';
import { backupTo } from '../db/init.js';
import { toUserDto } from '../http/dto.js';

export const DEFAULT_SETTINGS = {
  topMost: false,
  defaultMode: 'Detailed',
  simulateDay: 0,
  windowOpacity: 1,
  hideInFullscreen: true,
  notifyBeforeClass: true,
  notifyMinutesBeforeClass: 5,
  notifyClassStart: true,
  notifyClassEnd: true,
  notifyAfterSchool: true,
  focusModeEnabled: false,
  showTaskbarStrip: true,
  autoStartWithWindows: false,
  serverBaseUrl: '',
  autoSyncOnStartup: true,
};

export const POSITION_DEFINITIONS = [
  { id: 1, name: '班长', limit: 1, order: 1 },
  { id: 2, name: '副班长', limit: 1, order: 2 },
  { id: 3, name: '团支书', limit: 1, order: 3 },
  { id: 4, name: '学习委员', limit: 1, order: 4 },
  { id: 5, name: '纪律委员', limit: 1, order: 5 },
  { id: 6, name: '劳动委员', limit: 1, order: 6 },
  { id: 7, name: '文艺委员', limit: 1, order: 7 },
  { id: 8, name: '体育委员', limit: 1, order: 8 },
  { id: 9, name: '生活委员', limit: 1, order: 9 },
  { id: 10, name: '宣传委员', limit: 1, order: 10 },
];

const DEFAULT_WEATHER = {
  city: '上海',
  latitude: 31.2205,
  longitude: 121.4245,
  timezone: 'Asia/Shanghai',
  enabled: true,
};

const DEFAULT_TERM = {
  academicYear: `${new Date().getFullYear()}-${new Date().getFullYear() + 1}`,
  termStart: `${new Date().getFullYear()}-09-01`,
  termEnd: `${new Date().getFullYear() + 1}-01-20`,
};

const DEFAULT_PUSH = {
  vapidPublicKey: process.env.VAPID_PUBLIC_KEY || '',
  vapidPrivateKey: process.env.VAPID_PRIVATE_KEY || '',
  enabled: false,
};

const ALLOWED_UPLOAD_EXTENSIONS = new Set([
  '.png', '.jpg', '.jpeg', '.gif', '.webp', '.svg', '.pdf', '.doc', '.docx',
  '.xls', '.xlsx', '.ppt', '.pptx', '.txt', '.zip',
]);

function today() {
  return new Date().toISOString().slice(0, 10);
}

function parseJson(value, fallback) {
  if (Array.isArray(value) || (value && typeof value === 'object')) return value;
  if (typeof value !== 'string') return fallback;
  try {
    return JSON.parse(value);
  } catch {
    return fallback;
  }
}

function stripHtml(value) {
  return String(value || '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();
}

function setting(key, fallback) {
  return store.getSetting(key) ?? fallback;
}

// ========== 设置与职位 ==========
export function getAppSettings(userId) {
  return { ...DEFAULT_SETTINGS, ...setting(`appSettings:${userId}`, {}) };
}

export function saveAppSettings(userId, patch) {
  const next = { ...getAppSettings(userId), ...patch };
  store.setSetting(`appSettings:${userId}`, next);
  return next;
}

export function getPositions() {
  const limits = setting('positionLimits', {});
  const users = store.getAllUsers();
  return POSITION_DEFINITIONS.map((position) => ({
    ...position,
    limit: limits[position.id] ?? position.limit,
    current: users.filter((user) => user.position === position.name || user.position2 === position.name).length,
  }));
}

export function getPositionLimits() {
  return getPositions().map((position) => ({
    positionId: position.id,
    positionName: position.name,
    limit: position.limit,
    current: position.current,
  }));
}

export function savePositionLimits(limits) {
  if (!Array.isArray(limits)) throw new Error('职位限制格式错误');
  const next = { ...setting('positionLimits', {}) };
  for (const item of limits) {
    const id = Number(item.positionId);
    if (Number.isInteger(id)) next[id] = Math.max(0, Number(item.limit) || 0);
  }
  store.setSetting('positionLimits', next);
  return getPositionLimits();
}

export function getTermSettings() {
  return { ...DEFAULT_TERM, ...setting('termSettings', {}) };
}

export function saveTermSettings(data) {
  const next = { ...getTermSettings(), ...data };
  store.setSetting('termSettings', next);
  return next;
}

export function getPushConfig() {
  return { ...DEFAULT_PUSH, ...setting('pushConfig', {}) };
}

export function savePushConfig(data) {
  const next = { ...getPushConfig(), ...data };
  store.setSetting('pushConfig', next);
  return next;
}

export function testPushConfig() {
  const current = getPushConfig();
  return { ok: true, enabled: current.enabled, message: current.enabled ? '推送配置已就绪' : '当前推送未启用' };
}

// ========== 天气 ==========
export function getWeatherSettings() {
  return { ...DEFAULT_WEATHER, ...setting('weatherSettings', {}) };
}

async function fetchJson(url) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 8000);
  try {
    const response = await fetch(url, { signal: controller.signal });
    if (!response.ok) throw new Error(`上游服务返回 ${response.status}`);
    return await response.json();
  } finally {
    clearTimeout(timer);
  }
}

async function geocode(city) {
  const url = `https://geocoding-api.open-meteo.com/v1/search?name=${encodeURIComponent(city)}&count=1&language=zh&format=json`;
  const data = await fetchJson(url);
  const match = data.results?.[0];
  if (!match) throw new Error('未找到该城市');
  return { city: match.name || city, latitude: match.latitude, longitude: match.longitude, timezone: match.timezone || 'Asia/Shanghai' };
}

export async function saveWeatherSettings(data) {
  let next = { ...getWeatherSettings(), ...data };
  if (data.city && data.city !== getWeatherSettings().city && (data.latitude === undefined || data.longitude === undefined)) {
    next = { ...next, ...(await geocode(data.city)) };
  }
  store.setSetting('weatherSettings', next);
  return next;
}

function fallbackWeather(settings) {
  const currentDate = new Date();
  return {
    current: {
      temperature: 22,
      weatherCode: 0,
      windSpeed: 3,
      humidity: 60,
      pressure: 1013,
      visibility: 10,
      feelsLike: 22,
    },
    daily: Array.from({ length: 7 }, (_, index) => {
      const date = new Date(currentDate.getTime() + index * 86400000).toISOString().slice(0, 10);
      return {
        date,
        weatherCode: index % 3 === 0 ? 1 : 0,
        tempMax: 25 - (index % 3),
        tempMin: 17 - (index % 2),
        sunrise: '06:00',
        sunset: '17:30',
        uvIndex: 4,
        precipitationProbability: 10 * index,
      };
    }),
    hourly: Array.from({ length: 12 }, (_, index) => ({
      time: new Date(currentDate.getTime() + index * 3600000).toISOString(),
      temperature: 20 + Math.round(Math.sin(index / 2) * 3),
      weatherCode: 0,
      precipitationProbability: 0,
      windSpeed: 3,
    })),
    city: settings.city,
    updatedAt: new Date().toISOString(),
    source: 'offline-fallback',
  };
}

export async function getWeather(force = false) {
  const settings = getWeatherSettings();
  const cacheKey = `weatherCache:${settings.city}`;
  const cache = store.getSetting(cacheKey);
  if (!force && cache?.data && Date.now() - new Date(cache.updatedAt).getTime() < 30 * 60 * 1000) {
    return cache.data;
  }
  if (!settings.enabled) return fallbackWeather(settings);

  try {
    const query = new URLSearchParams({
      latitude: String(settings.latitude),
      longitude: String(settings.longitude),
      current: 'temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,surface_pressure,wind_speed_10m',
      daily: 'weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,uv_index_max,precipitation_probability_max',
      hourly: 'temperature_2m,weather_code,precipitation_probability,wind_speed_10m',
      timezone: settings.timezone,
      forecast_days: '7',
    });
    const data = await fetchJson(`https://api.open-meteo.com/v1/forecast?${query}`);
    const result = {
      current: {
        temperature: data.current.temperature_2m,
        weatherCode: data.current.weather_code,
        windSpeed: data.current.wind_speed_10m,
        humidity: data.current.relative_humidity_2m,
        pressure: data.current.surface_pressure,
        visibility: 10,
        feelsLike: data.current.apparent_temperature,
      },
      daily: data.daily.time.map((date, index) => ({
        date,
        weatherCode: data.daily.weather_code[index],
        tempMax: data.daily.temperature_2m_max[index],
        tempMin: data.daily.temperature_2m_min[index],
        sunrise: data.daily.sunrise[index]?.slice(11) || '',
        sunset: data.daily.sunset[index]?.slice(11) || '',
        uvIndex: data.daily.uv_index_max[index] || 0,
        precipitationProbability: data.daily.precipitation_probability_max[index] || 0,
      })),
      hourly: data.hourly.time.slice(0, 24).map((time, index) => ({
        time,
        temperature: data.hourly.temperature_2m[index],
        weatherCode: data.hourly.weather_code[index],
        precipitationProbability: data.hourly.precipitation_probability[index] || 0,
        windSpeed: data.hourly.wind_speed_10m[index],
      })),
      city: settings.city,
      updatedAt: new Date().toISOString(),
      source: 'open-meteo',
    };
    store.setSetting(cacheKey, { updatedAt: result.updatedAt, data: result });
    return result;
  } catch (error) {
    return { ...fallbackWeather(settings), source: 'offline-fallback', error: error.message };
  }
}

// ========== AI ==========
export function getClassContext() {
  const memos = store.getMemos(today())
    .map((memo) => `${memo.subject}: ${stripHtml(memo.content)}`)
    .join('；');
  const announcements = store.getAnnouncements()
    .slice(0, 3)
    .map((item) => `${item.title}：${stripHtml(item.content)}`)
    .join('；');
  const countdowns = store.getCountdowns()
    .slice(0, 3)
    .map((item) => `${item.title}（${item.target_date}）`)
    .join('；');
  return [
    `今天是 ${today()}。`,
    memos ? `今日作业：${memos}。` : '今日暂无作业记录。',
    announcements ? `近期公告：${announcements}。` : '近期暂无公告。',
    countdowns ? `倒计时：${countdowns}。` : '',
  ].filter(Boolean).join('\n');
}

export function getAIStatus() {
  const model = process.env.AI_MODEL || 'class-portal-local';
  return {
    enabled: true,
    model,
    models: [model, ...(process.env.AI_EXTRA_MODELS || '').split(',').filter(Boolean)],
    provider: process.env.AI_API_KEY || process.env.OPENAI_API_KEY ? 'openai-compatible' : 'local',
  };
}

export function getAIContextPreview() {
  const systemPrompt = '你是班级学习助手，用中文简洁、准确地回答，优先引用当前班级数据，不臆造未提供的信息。';
  const userContext = getClassContext();
  return { systemPrompt, userContext, messages: [{ role: 'system', content: `${systemPrompt}\n${userContext}` }] };
}

function localAIAnswer(messages) {
  const lastUser = [...messages].reverse().find((message) => message.role === 'user');
  const question = String(lastUser?.content || '');
  const context = getClassContext();
  if (/作业|备忘|任务/.test(question)) return `根据班级当前记录：\n${context}\n建议先完成今日作业，再按截止日期安排长期任务。`;
  if (/公告|通知|活动/.test(question)) return `${context}\n以上是目前的公告与活动信息；如需完整列表可前往公告或日历页面查看。`;
  if (/倒计时|考试/.test(question)) return `${context}\n离最近的目标还有一段时间，建议按科目拆分复习计划。`;
  return `我已读取当前班级数据：\n${context}\n关于“${stripHtml(question).slice(0, 80)}”，可以先查阅站内相关模块；继续提问时我会结合这些数据给出更具体的建议。`;
}

async function remoteAIAnswer(messages, model, temperature) {
  const apiKey = process.env.AI_API_KEY || process.env.OPENAI_API_KEY;
  const baseUrl = (process.env.AI_BASE_URL || process.env.OPENAI_BASE_URL || 'https://api.openai.com/v1').replace(/\/+$/, '');
  const preview = getAIContextPreview();
  const body = {
    model: model || getAIStatus().model,
    temperature: temperature ?? 0.7,
    messages: [{ role: 'system', content: `${preview.systemPrompt}\n${preview.userContext}` }, ...messages],
  };
  const data = await fetchJsonWithPost(`${baseUrl}/chat/completions`, body, apiKey);
  return data.choices?.[0]?.message?.content || '未获得模型回复';
}

async function fetchJsonWithPost(url, body, apiKey) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 20000);
  try {
    const response = await fetch(url, {
      method: 'POST',
      signal: controller.signal,
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${apiKey}` },
      body: JSON.stringify(body),
    });
    if (!response.ok) throw new Error(`AI 上游返回 ${response.status}`);
    return await response.json();
  } finally {
    clearTimeout(timer);
  }
}

function emptyAIStats(date = today()) {
  return { totalChats: 0, totalTokens: 0, todayChats: 0, todayTokens: 0, topUsers: [], date };
}

export function getAIStats() {
  const stats = { ...emptyAIStats(), ...setting('aiStats', {}) };
  if (stats.date !== today()) {
    stats.date = today();
    stats.todayChats = 0;
    stats.todayTokens = 0;
  }
  const { date, ...result } = stats;
  return result;
}

function recordAIUsage(userId, tokens) {
  const stats = getAIStats();
  const counts = setting('aiUserCounts', {});
  counts[userId] = (counts[userId] || 0) + 1;
  store.setSetting('aiUserCounts', counts);
  const users = store.getAllUsers();
  const topUsers = Object.entries(counts)
    .map(([id, count]) => {
      const user = users.find((candidate) => candidate.id === Number(id));
      return { userId: Number(id), name: user?.display_name || `用户${id}`, count };
    })
    .sort((a, b) => b.count - a.count)
    .slice(0, 5);
  store.setSetting('aiStats', {
    ...stats,
    date: today(),
    totalChats: stats.totalChats + 1,
    totalTokens: stats.totalTokens + tokens,
    todayChats: stats.todayChats + 1,
    todayTokens: stats.todayTokens + tokens,
    topUsers,
  });
}

export async function chatWithAI(userId, payload) {
  const messages = Array.isArray(payload.messages) ? payload.messages : [];
  const content = await (getAIStatus().provider === 'openai-compatible'
    ? remoteAIAnswer(messages, payload.model, payload.temperature).catch(() => localAIAnswer(messages))
    : Promise.resolve(localAIAnswer(messages)));
  const promptTokens = Math.ceil(messages.reduce((sum, item) => sum + String(item.content || '').length, 0) / 3);
  const completionTokens = Math.ceil(content.length / 3);
  recordAIUsage(userId, promptTokens + completionTokens);
  return {
    message: { role: 'assistant', content },
    usage: { promptTokens, completionTokens, totalTokens: promptTokens + completionTokens },
  };
}

export async function testAI(model, prompt) {
  const result = await chatWithAI(0, { messages: [{ role: 'user', content: prompt || '请测试连接' }], model });
  return { ok: true, model: model || getAIStatus().model, reply: result.message.content };
}

export function getAstrbotSessions() {
  return setting('astrbotSessions', []);
}

export function cleanAstrbotSessions(ids) {
  const set = new Set(ids || []);
  const sessions = getAstrbotSessions().filter((session) => !set.has(session.id));
  store.setSetting('astrbotSessions', sessions);
  return sessions;
}

export function getDmReports() {
  return setting('dmReports', []);
}

export function createDmReport(reporterId, reporterName, threadId, messageId, reason) {
  const reports = getDmReports();
  const report = {
    id: Date.now(),
    reporterId,
    reporterName,
    threadId,
    messageId,
    reason,
    status: 'pending',
    createdAt: new Date().toISOString(),
  };
  store.setSetting('dmReports', [report, ...reports]);
  return report;
}

export function handleDmReport(id, userId) {
  const reports = getDmReports();
  const report = reports.find((item) => item.id === Number(id));
  if (!report) throw new Error('举报不存在');
  report.status = 'handled';
  report.handledAt = new Date().toISOString();
  report.handledBy = userId;
  store.setSetting('dmReports', reports);
  return report;
}

// ========== 统计与日志 ==========
export function getHomeworkStats(days = 30) {
  const range = Math.min(Math.max(Number(days) || 30, 1), 365);
  const since = new Date(Date.now() - (range - 1) * 86400000).toISOString().slice(0, 10);
  const memos = store.getMemosSince(since);
  const doneRows = store.getHomeworkDoneSince(since);
  const subjectMap = new Map();
  const dateMap = new Map();

  for (const memo of memos) {
    const subject = memo.subject || '其他';
    const current = subjectMap.get(subject) || { subject, total: 0, completed: 0 };
    current.total += 1;
    subjectMap.set(subject, current);
    const date = memo.date;
    const byDate = dateMap.get(date) || { date, total: 0, completed: 0 };
    byDate.total += 1;
    dateMap.set(date, byDate);
  }

  let completedItems = 0;
  let totalItems = memos.length;
  for (const row of doneRows) {
    const items = parseJson(row.items, []);
    totalItems += items.length;
    const completed = items.length ? items.filter((item) => item.done).length : (row.done ? 1 : 0);
    completedItems += completed;
    const bySubject = subjectMap.get(row.subject) || { subject: row.subject || '其他', total: 0, completed: 0 };
    bySubject.completed += completed;
    subjectMap.set(bySubject.subject, bySubject);
    const byDate = dateMap.get(row.date) || { date: row.date, total: 0, completed: 0 };
    byDate.completed += completed;
    dateMap.set(row.date, byDate);
  }

  const logs = store.getAdminLogs(300);
  const logCounts = new Map();
  for (const log of logs) {
    logCounts.set(log.user_id, (logCounts.get(log.user_id) || 0) + 1);
  }

  return {
    totalMemos: memos.length,
    totalItems,
    completedItems,
    completionRate: totalItems ? Math.round((completedItems / totalItems) * 100) : 0,
    bySubject: [...subjectMap.values()],
    byDate: [...dateMap.values()].sort((a, b) => a.date.localeCompare(b.date)),
    topUsers: [...logCounts.entries()].map(([userId, count]) => {
      const user = store.getUserById(Number(userId));
      return { userId: Number(userId), name: user?.display_name || `用户${userId}`, count };
    }).sort((a, b) => b.count - a.count).slice(0, 5),
  };
}

export function getSystemLogEntries(lines = 300) {
  return store.getAdminLogs(Math.min(Number(lines) || 300, 1000)).map((log) => ({
    timestamp: log.created_at,
    level: log.action === 'error' ? 'error' : 'info',
    message: `${log.module}: ${log.action} ${log.detail || ''}`.trim(),
    context: { userName: log.user_name, ip: log.ip },
  }));
}

export function getRawLogs(limit = 5000) {
  return getSystemLogEntries(limit).map((log) => `${log.timestamp} [${log.level}] ${log.message}`);
}

// ========== 备份 ==========
export function getBackupDirectory() {
  const directory = resolve(dirname(config.DB_PATH), 'backups');
  fs.mkdirSync(directory, { recursive: true });
  return directory;
}

export function getBackups() {
  const directory = getBackupDirectory();
  return fs.readdirSync(directory)
    .filter((name) => name.endsWith('.db'))
    .map((filename) => {
      const stat = fs.statSync(join(directory, filename));
      return { id: filename, filename, size: stat.size, createdAt: stat.mtime.toISOString(), type: 'full' };
    })
    .sort((a, b) => b.createdAt.localeCompare(a.createdAt));
}

export function createBackup() {
  const filename = `class-portal-${new Date().toISOString().replace(/[:.]/g, '-')}.db`;
  // VACUUM INTO 生成一致性快照，无需停写
  backupTo(join(getBackupDirectory(), filename));
  return getBackups().find((backup) => backup.id === filename);
}

export function getBackupFile(id) {
  const safeName = basename(id);
  if (safeName !== id || !safeName.endsWith('.db')) return null;
  const file = join(getBackupDirectory(), safeName);
  return fs.existsSync(file) ? file : null;
}

// ========== 首页与用户 ==========
export function getGreeting(user) {
  const hour = new Date().getHours();
  const period = hour < 6 ? '夜深了' : hour < 12 ? '早上好' : hour < 18 ? '下午好' : '晚上好';
  return { text: `${period}，${user?.display_name || '同学'}！` };
}

export function getHomeLayout(user) {
  return {
    blocks: [
      { type: 'hero', data: {} },
      { type: 'quickCards', data: {} },
      { type: 'homework', data: {} },
      { type: 'announcements', data: {} },
      { type: 'birthdays', data: {} },
      { type: 'duty', data: {} },
      { type: 'countdowns', data: {} },
    ],
    canEdit: (user?.role_level ?? 0) >= 2,
  };
}

export function markAnnouncementsSeen(userId, ids) {
  const existing = new Set(setting(`announcementsSeen:${userId}`, []));
  for (const id of ids || []) existing.add(Number(id));
  store.setSetting(`announcementsSeen:${userId}`, [...existing]);
  return [...existing];
}

export function completeSetup(userId, data) {
  const password = String(data.password || '');
  if (password.length < 6) throw new Error('密码至少 6 位');
  const existing = store.getUserById(userId);
  if (!existing) throw new Error('用户不存在');

  const username = String(data.username || existing.username).trim().toLowerCase();
  const owner = store.getUserByUsername(username);
  if (owner && owner.id !== userId) throw new Error('用户名已被占用');

  if (username !== existing.username) {
    store.getDb().run('UPDATE users SET username = ? WHERE id = ?', [username, userId]);
  }
  store.updateUser(userId, {
    password_hash: hashPassword(password),
    first_login: 0,
    gender: data.gender || existing.gender || '',
  });
  store.revokeAllUserRefreshTokens(userId);
  return toUserDto(store.getUserById(userId));
}

export function updateProfileField(userId, field, value) {
  const mapping = {
    signature: 'signature',
    birthday: 'birthday',
    gender: 'gender',
  };
  const column = mapping[field];
  if (!column) throw new Error('不支持的字段');
  return toUserDto(store.updateUser(userId, { [column]: value }));
}

export function updateProfile(userId, data) {
  const patch = {};
  const mapping = {
    displayName: 'display_name',
    signature: 'signature',
    birthday: 'birthday',
    gender: 'gender',
    avatar: 'avatar',
    showSignature: 'show_signature',
    showBirthday: 'show_birthday',
  };
  for (const [key, column] of Object.entries(mapping)) {
    if (data[key] !== undefined) patch[column] = data[key];
  }
  return toUserDto(store.updateUser(userId, patch));
}

// ========== 附件与反馈 ==========
export function attachmentType(filename) {
  const extension = extname(filename).toLowerCase();
  if (['.png', '.jpg', '.jpeg', '.gif', '.webp', '.svg'].includes(extension)) return 'image';
  if (['.zip'].includes(extension)) return 'archive';
  return 'document';
}

export function makeUpload() {
  return multer({
    storage: multer.diskStorage({
      destination: (req, file, callback) => {
        fs.mkdirSync(config.UPLOAD_DIR, { recursive: true });
        callback(null, config.UPLOAD_DIR);
      },
      filename: (req, file, callback) => {
        const extension = extname(file.originalname).toLowerCase();
        callback(null, `${crypto.randomUUID()}${extension}`);
      },
    }),
    limits: { fileSize: config.MAX_FILE_SIZE },
    fileFilter: (req, file, callback) => {
      const extension = extname(file.originalname).toLowerCase();
      callback(null, ALLOWED_UPLOAD_EXTENSIONS.has(extension));
    },
  });
}

export function saveResourceAttachment(resource, resourceId, file) {
  const key = `attachments:${resource}:${resourceId}`;
  const list = setting(key, []);
  const attachment = {
    id: crypto.randomUUID(),
    name: Buffer.from(file.originalname, 'latin1').toString('utf8'),
    type: attachmentType(file.originalname),
    size: file.size,
    url: `/uploads/${file.filename}`,
    uploadedAt: new Date().toISOString(),
  };
  store.setSetting(key, [...list, attachment]);
  return attachment;
}

export function deleteResourceAttachment(resource, resourceId, attachmentId) {
  const key = `attachments:${resource}:${resourceId}`;
  const list = setting(key, []);
  const target = list.find((item) => item.id === attachmentId);
  store.setSetting(key, list.filter((item) => item.id !== attachmentId));
  if (target?.url) {
    const filename = basename(target.url);
    const file = join(config.UPLOAD_DIR, filename);
    if (fs.existsSync(file)) fs.unlinkSync(file);
  }
  return setting(key, []);
}

export function getResourceAttachments(resource, resourceId) {
  return setting(`attachments:${resource}:${resourceId}`, []);
}

export function createFeedback(userId, userName, data) {
  const feedback = {
    id: crypto.randomUUID(),
    userId,
    userName,
    title: String(data.title || '').trim(),
    content: String(data.content || '').trim(),
    type: data.type || 'suggestion',
    createdAt: new Date().toISOString(),
  };
  if (!feedback.title || !feedback.content) throw new Error('标题和内容不能为空');
  const list = setting('feedbacks', []);
  store.setSetting('feedbacks', [feedback, ...list]);
  return feedback;
}

// ========== 好友与消息导入导出 ==========
export function getFriends(userId) {
  const selected = new Set(setting(`friends:${userId}`, []));
  return store.getFriends(userId).map((friend) => ({ ...friend, isFriend: selected.size === 0 || selected.has(friend.id) }));
}

export function addFriend(userId, friendId) {
  const list = new Set(setting(`friends:${userId}`, []));
  list.add(Number(friendId));
  store.setSetting(`friends:${userId}`, [...list]);
  return getFriends(userId);
}

export function removeFriend(userId, friendId) {
  const list = new Set(setting(`friends:${userId}`, []));
  list.delete(Number(friendId));
  store.setSetting(`friends:${userId}`, [...list]);
  return getFriends(userId);
}

export function exportMessages(threadId, userId) {
  const thread = store.getMessageThread(threadId);
  const participantIds = parseJson(thread?.participant_ids, []);
  if (!thread || !participantIds.includes(userId)) throw new Error('会话不存在或无权导出');
  return {
    version: 1,
    threadId,
    exportedAt: new Date().toISOString(),
    messages: store.getThreadMessages(threadId),
  };
}

export function importMessages(threadId, userId, payload) {
  const thread = store.getMessageThread(threadId);
  const participantIds = parseJson(thread?.participant_ids, []);
  if (!thread || !participantIds.includes(userId)) throw new Error('会话不存在或无权导入');
  const messages = Array.isArray(payload?.messages) ? payload.messages : [];
  const user = store.getUserById(userId);
  let imported = 0;
  for (const message of messages) {
    const text = String(message.text || message.content || '').trim();
    if (!text) continue;
    store.sendMessage(threadId, userId, user?.display_name || '导入用户', text, false);
    imported += 1;
  }
  return { ok: true, imported };
}

// ========== 课表同步 ==========
export function saveTimetableBackup() {
  store.setSetting('timetableBackup', { entries: store.getTimetable(), savedAt: new Date().toISOString() });
}

export function getSyncStatus() {
  const status = setting('timetableSyncStatus', { status: 'idle' });
  const autoSync = setting('timetableAutoSync', true);
  return { ...status, autoSync };
}

export async function syncTimetableFromServer(serverUrl, authorization) {
  const url = new URL(serverUrl);
  if (!['http:', 'https:'].includes(url.protocol)) throw new Error('同步地址必须使用 http 或 https');
  const allowed = (process.env.SYNC_ALLOWED_ORIGINS || 'http://localhost:3000,http://127.0.0.1:3000')
    .split(',').map((item) => item.trim());
  if (!allowed.includes(url.origin)) throw new Error('该同步地址不在允许列表中');

  const response = await fetch(new URL('/api/timetable', url), {
    headers: authorization ? { Authorization: authorization } : {},
    signal: AbortSignal.timeout(10000),
  });
  if (!response.ok) throw new Error(`同步服务器返回 ${response.status}`);
  const data = await response.json();
  const entries = data.timetable || data;
  if (!Array.isArray(entries)) throw new Error('同步数据格式错误');
  saveTimetableBackup();
  store.saveTimetable(entries);
  const status = { status: 'synced', lastSync: new Date().toISOString(), source: url.origin };
  store.setSetting('timetableSyncStatus', status);
  return status;
}

export function restoreTimetableBackup() {
  const backup = setting('timetableBackup', null);
  if (!backup?.entries) throw new Error('暂无可恢复的课表备份');
  store.saveTimetable(backup.entries);
  const status = { status: 'restored', lastSync: new Date().toISOString(), source: backup.savedAt };
  store.setSetting('timetableSyncStatus', status);
  return status;
}

export function setAutoSync(enabled) {
  store.setSetting('timetableAutoSync', Boolean(enabled));
  return getSyncStatus();
}
