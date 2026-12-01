import * as core from '../services/core.js';
import * as store from '../db/store.js';
import {
  authMiddleware,
  requireAdmin,
  requireSuperAdmin,
  requireRole,
} from '../auth/jwt.js';

const upload = core.makeUpload();

function route(handler) {
  return async (req, res) => {
    try {
      await handler(req, res);
    } catch (error) {
      console.error(`[API ${req.method} ${req.path}]`, error);
      if (!res.headersSent) {
        const status = Number.isInteger(error.status) ? error.status : 400;
        res.status(status).json({ error: error.message || '请求失败', code: 'BAD_REQUEST' });
      }
    }
  };
}

function integer(value) {
  const parsed = Number.parseInt(value, 10);
  if (!Number.isFinite(parsed)) throw new Error('ID 格式错误');
  return parsed;
}

function aggregateDone(date) {
  const rows = store.getHomeworkDone(date);
  const items = rows.flatMap((row) => {
    let parsed = [];
    try {
      parsed = JSON.parse(row.items || '[]');
    } catch {
      parsed = [];
    }
    if (!Array.isArray(parsed) || !parsed.length) {
      return [{ id: `${row.subject}-done`, text: row.subject || '作业', done: Boolean(row.done) }];
    }
    return parsed.map((item) => ({ ...item, done: Boolean(item.done) }));
  });
  return {
    date,
    subject: '',
    done: items.length > 0 && items.every((item) => item.done),
    items,
  };
}

function calendarPatch(body) {
  const result = {};
  const mapping = {
    title: 'title',
    start: 'start_time',
    end: 'end_time',
    allDay: 'all_day',
    type: 'type',
    desc: 'desc',
    color: 'color',
  };
  for (const [key, column] of Object.entries(mapping)) {
    if (body[key] !== undefined) result[column] = body[key];
  }
  return result;
}

function countdownPatch(body) {
  const result = {};
  if (body.title !== undefined) result.title = body.title;
  if (body.targetDate !== undefined) result.target_date = body.targetDate;
  if (body.color !== undefined) result.color = body.color;
  return result;
}

function voteResult(id, userId) {
  const result = store.getVoteResults(id);
  if (!result?.vote) throw new Error('投票不存在');
  const record = store.getVoteRecord(id, userId);
  return {
    ...result,
    myVote: record ? JSON.parse(record.option_ids || '[]') : undefined,
  };
}

export function registerApiExtensions(app) {
  // ---------- 认证与个人资料 ----------
  app.post('/api/complete-setup', authMiddleware, route((req, res) => {
    const user = core.completeSetup(req.user.userId, req.body);
    res.json({ user, ok: true });
  }));

  app.put('/api/me/profile', authMiddleware, route((req, res) => {
    res.json({ user: core.updateProfile(req.user.userId, req.body), ok: true });
  }));

  for (const field of ['signature', 'birthday', 'gender']) {
    app.put(`/api/me/${field}`, authMiddleware, route((req, res) => {
      res.json({ user: core.updateProfileField(req.user.userId, field, req.body[field]), ok: true });
    }));
  }

  app.get('/api/positions', route((req, res) => {
    res.json({ positions: core.getPositions() });
  }));

  // ---------- 首页 ----------
  app.get('/api/greeting', authMiddleware, route((req, res) => {
    res.json(core.getGreeting(store.getUserById(req.user.userId)));
  }));

  app.get('/api/home-layout', authMiddleware, route((req, res) => {
    res.json(core.getHomeLayout(store.getUserById(req.user.userId)));
  }));

  app.get('/api/today', authMiddleware, route((req, res) => {
    const date = new Date().toISOString().slice(0, 10);
    res.json({
      date,
      memos: store.getMemos(date),
      done: aggregateDone(date),
      longHomeworks: store.getLongHomeworks(),
      courseState: store.getCurrentCourseState(),
    });
  }));

  app.get('/api/memo', authMiddleware, route((req, res) => {
    const date = String(req.query.date || new Date().toISOString().slice(0, 10));
    res.json({
      memos: store.getMemos(date),
      done: aggregateDone(date),
      longHomeworks: store.getLongHomeworks(),
    });
  }));

  app.post('/api/announcements/seen', authMiddleware, route((req, res) => {
    res.json({ ok: true, ids: core.markAnnouncementsSeen(req.user.userId, req.body.ids) });
  }));

  app.post('/api/feedback', authMiddleware, route((req, res) => {
    const user = store.getUserById(req.user.userId);
    res.json({ ok: true, feedback: core.createFeedback(req.user.userId, user?.display_name || '', req.body) });
  }));

  // ---------- 课表 ----------
  app.put('/api/timetable', requireAdmin, route((req, res) => {
    core.saveTimetableBackup();
    const timetable = store.saveTimetable(req.body.timetable || []);
    store.addAdminLog(req.user.userId, req.user.username, 'timetable', 'save', `${timetable.length} 节`, req.ip || '');
    res.json({ timetable, ok: true });
  }));

  app.post('/api/timetable/sync', requireAdmin, route(async (req, res) => {
    const status = await core.syncTimetableFromServer(req.body.serverUrl, req.headers.authorization);
    res.json({ ok: true, ...status });
  }));

  app.post('/api/timetable/restore-backup', requireAdmin, route((req, res) => {
    res.json({ ok: true, ...core.restoreTimetableBackup() });
  }));

  app.get('/api/timetable/sync-status', requireAdmin, route((req, res) => {
    res.json(core.getSyncStatus());
  }));

  app.put('/api/timetable/auto-sync', requireAdmin, route((req, res) => {
    res.json({ ok: true, ...core.setAutoSync(req.body.enabled) });
  }));

  // ---------- 日历与倒计时字段适配 ----------
  app.put('/api/calendar/:id', requireAdmin, route((req, res) => {
    res.json({ event: store.updateCalendarEvent(integer(req.params.id), calendarPatch(req.body)), ok: true });
  }));

  app.put('/api/countdown/:id', authMiddleware, route((req, res) => {
    res.json({ countdown: store.updateCountdown(integer(req.params.id), countdownPatch(req.body)), ok: true });
  }));

  // ---------- 投票 ----------
  app.post('/api/vote', requireRole(1), route((req, res) => {
    const options = (Array.isArray(req.body.options) ? req.body.options : [])
      .map((text) => String(text).trim())
      .filter(Boolean)
      .map((text, index) => ({ id: index + 1, text, count: 0, users: [] }));
    if (!String(req.body.title || '').trim() || options.length < 2) throw new Error('请填写标题和至少两个选项');
    const vote = store.createVote(
      String(req.body.title).trim(),
      options,
      req.body.type === 'multi' ? 'multi' : 'single',
      Boolean(req.body.anonymous),
      req.body.deadline || '',
      req.user.userId
    );
    res.json({ vote, ok: true });
  }));

  app.get('/api/vote/:id/results', authMiddleware, route((req, res) => {
    res.json(voteResult(integer(req.params.id), req.user.userId));
  }));

  app.get('/api/vote/:id', authMiddleware, route((req, res) => {
    res.json(voteResult(integer(req.params.id), req.user.userId));
  }));

  // ---------- 活动接龙 ----------
  app.post('/api/activities', requireRole(1), route((req, res) => {
    if (!String(req.body.title || '').trim()) throw new Error('请填写活动标题');
    const activity = store.createActivity({ ...req.body, createdBy: req.user.userId });
    res.json({ activity, ok: true });
  }));

  app.get('/api/activities', authMiddleware, route((req, res) => {
    res.json({ activities: store.getActivities() });
  }));

  app.post('/api/activities/:id/join', authMiddleware, route((req, res) => {
    const user = store.getUserById(req.user.userId);
    const activity = store.joinActivity(integer(req.params.id), req.user.userId, user?.display_name || '', user?.position || '');
    if (!activity) throw new Error('活动不存在');
    res.json({ activity, ok: true });
  }));

  app.post('/api/activities/:id/kick', requireAdmin, route((req, res) => {
    const activity = store.kickActivity(integer(req.params.id), integer(req.body.userId));
    if (!activity) throw new Error('活动不存在');
    res.json({ activity, ok: true });
  }));

  // ---------- 消息、好友与举报 ----------
  app.get('/api/messages/export', authMiddleware, route((req, res) => {
    const data = core.exportMessages(String(req.query.thread || ''), req.user.userId);
    res.setHeader('Content-Disposition', `attachment; filename="chat-${data.threadId}.json"`);
    res.json(data);
  }));

  app.post('/api/messages/import', authMiddleware, route((req, res) => {
    res.json(core.importMessages(String(req.body.thread || ''), req.user.userId, req.body.data));
  }));

  app.get('/api/friends', authMiddleware, route((req, res) => {
    res.json({ friends: core.getFriends(req.user.userId) });
  }));

  app.post('/api/friends', authMiddleware, route((req, res) => {
    res.json({ ok: true, friends: core.addFriend(req.user.userId, integer(req.body.userId)) });
  }));

  app.delete('/api/friends/:userId', authMiddleware, route((req, res) => {
    res.json({ ok: true, friends: core.removeFriend(req.user.userId, integer(req.params.userId)) });
  }));

  app.post('/api/messages/:messageId/report', authMiddleware, route((req, res) => {
    const user = store.getUserById(req.user.userId);
    core.createDmReport(
      req.user.userId,
      user?.display_name || '',
      req.body.thread || '',
      req.params.messageId,
      String(req.body.reason || '').trim()
    );
    res.json({ ok: true });
  }));

  // ---------- 附件 ----------
  app.post('/api/announcements/:id/attachments', requireAdmin, upload.single('file'), route((req, res) => {
    if (!req.file) throw new Error('文件类型不受支持或文件为空');
    res.json({ attachment: core.saveResourceAttachment('announcement', req.params.id, req.file), ok: true });
  }));

  app.delete('/api/announcements/:id/attachments/:attachmentId', requireAdmin, route((req, res) => {
    res.json({ ok: true, attachments: core.deleteResourceAttachment('announcement', req.params.id, req.params.attachmentId) });
  }));

  app.post('/api/funds/:id/attachments', authMiddleware, upload.single('file'), route((req, res) => {
    if (!req.file) throw new Error('文件类型不受支持或文件为空');
    res.json({ attachment: core.saveResourceAttachment('fund', req.params.id, req.file), ok: true });
  }));

  app.delete('/api/funds/:id/attachments/:attachmentId', authMiddleware, route((req, res) => {
    res.json({ ok: true, attachments: core.deleteResourceAttachment('fund', req.params.id, req.params.attachmentId) });
  }));

  // ---------- 天气 ----------
  app.get('/api/weather', authMiddleware, route(async (req, res) => {
    res.json(await core.getWeather(req.query.refresh === '1'));
  }));

  app.get('/api/weather/settings', authMiddleware, route((req, res) => {
    res.json(core.getWeatherSettings());
  }));

  app.put('/api/weather/settings', requireAdmin, route(async (req, res) => {
    res.json({ ok: true, ...(await core.saveWeatherSettings(req.body)) });
  }));

  // ---------- AI ----------
  app.get('/api/ai/status', authMiddleware, route((req, res) => {
    res.json(core.getAIStatus());
  }));

  app.post('/api/ai/chat', authMiddleware, route(async (req, res) => {
    res.json(await core.chatWithAI(req.user.userId, req.body));
  }));

  app.get('/api/ai/context-preview', authMiddleware, route((req, res) => {
    res.json(core.getAIContextPreview());
  }));

  app.post('/api/ai/test', requireAdmin, route(async (req, res) => {
    res.json(await core.testAI(req.body.model, req.body.prompt));
  }));

  // ---------- 统计 ----------
  app.get('/api/stats', authMiddleware, route((req, res) => {
    res.json(core.getHomeworkStats(req.query.days));
  }));

  // ---------- 后台管理 ----------
  app.get('/api/admin/positions', requireAdmin, route((req, res) => {
    res.json({ positions: core.getPositionLimits() });
  }));

  app.put('/api/position-limits', requireAdmin, route((req, res) => {
    res.json({ ok: true, positions: core.savePositionLimits(req.body.limits) });
  }));

  app.get('/api/admin/syslog', requireSuperAdmin, route((req, res) => {
    res.json({ logs: core.getSystemLogEntries(req.query.lines), path: store.getSetting('syslogPath') || '' });
  }));

  app.put('/api/admin/syslog', requireSuperAdmin, route((req, res) => {
    const path = String(req.body.path || '');
    store.setSetting('syslogPath', path);
    res.json({ ok: true, path });
  }));

  app.get('/api/admin/raw-logs', requireSuperAdmin, route((req, res) => {
    res.json({ logs: core.getRawLogs(req.query.limit) });
  }));

  app.get('/api/backups', requireAdmin, route((req, res) => {
    res.json({ backups: core.getBackups() });
  }));

  app.post('/api/backups/run', requireSuperAdmin, route((req, res) => {
    res.json({ ok: true, backup: core.createBackup() });
  }));

  app.get('/api/backups/:id/download', requireSuperAdmin, route((req, res) => {
    const file = core.getBackupFile(req.params.id);
    if (!file) return res.status(404).json({ error: '备份不存在' });
    res.download(file, req.params.id);
  }));

  app.get('/api/push', requireAdmin, route((req, res) => {
    res.json(core.getPushConfig());
  }));

  app.put('/api/push', requireSuperAdmin, route((req, res) => {
    res.json({ ok: true, ...core.savePushConfig(req.body) });
  }));

  app.post('/api/push/test', requireSuperAdmin, route((req, res) => {
    res.json(core.testPushConfig());
  }));

  app.get('/api/term', requireAdmin, route((req, res) => {
    res.json(core.getTermSettings());
  }));

  app.put('/api/term', requireSuperAdmin, route((req, res) => {
    res.json({ ok: true, ...core.saveTermSettings(req.body) });
  }));

  app.get('/api/admin/ai-stats', requireAdmin, route((req, res) => {
    res.json(core.getAIStats());
  }));

  app.get('/api/admin/astrbot-sessions', requireAdmin, route((req, res) => {
    res.json({ sessions: core.getAstrbotSessions() });
  }));

  app.post('/api/admin/astrbot-sessions/clean', requireAdmin, route((req, res) => {
    res.json({ ok: true, sessions: core.cleanAstrbotSessions(req.body.ids) });
  }));

  app.get('/api/admin/dm-reports', requireAdmin, route((req, res) => {
    res.json({ reports: core.getDmReports() });
  }));

  app.post('/api/admin/dm-reports/:id/done', requireAdmin, route((req, res) => {
    res.json({ ok: true, report: core.handleDmReport(req.params.id, req.user.userId) });
  }));

  // ---------- 桌面端设置 ----------
  app.get('/api/settings', authMiddleware, route((req, res) => {
    res.json(core.getAppSettings(req.user.userId));
  }));

  app.put('/api/settings', authMiddleware, route((req, res) => {
    res.json({ ok: true, ...core.saveAppSettings(req.user.userId, req.body) });
  }));
}
