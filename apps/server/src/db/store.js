// 数据访问层 —— node:sqlite（Node 内置驱动）
// 说明：写入即落盘（WAL），不再需要"全库导出"；所有语句走 prepared statement。
import { getDB } from './init.js';
import bcrypt from 'bcryptjs';
import crypto from 'crypto';
import { computeCourseState } from '../services/course-state.js';
import * as dmCrypto from '../services/dm-crypto.js';

function getDb() {
  return getDB();
}

/** undefined → null、boolean → 0/1、Date → ISO，避免驱动抛 "Unsupported type" */
function bind(params) {
  return params.map((value) => {
    if (value === undefined) return null;
    if (typeof value === 'boolean') return value ? 1 : 0;
    if (value instanceof Date) return value.toISOString();
    return value;
  });
}

const one = (sql, ...params) => getDb().prepare(sql).get(...bind(params)) ?? null;
const many = (sql, ...params) => getDb().prepare(sql).all(...bind(params));
const write = (sql, ...params) => getDb().prepare(sql).run(...bind(params));

function tx(fn) {
  const db = getDb();
  db.exec('BEGIN');
  try {
    const result = fn();
    db.exec('COMMIT');
    return result;
  } catch (error) {
    db.exec('ROLLBACK');
    throw error;
  }
}

function nowStr() {
  return new Date().toLocaleString('zh-CN', { hour12: false });
}

function parseJson(value, fallback) {
  if (Array.isArray(value) || (value && typeof value === 'object')) return value;
  if (typeof value !== 'string' || !value) return fallback;
  try {
    return JSON.parse(value);
  } catch {
    return fallback;
  }
}

function hashPassword(password) {
  return bcrypt.hashSync(password, 10);
}

function verifyPassword(password, hash) {
  return bcrypt.compareSync(password, hash);
}

function hashToken(token) {
  return crypto.createHash('sha256').update(token).digest('hex');
}

// ========== 用户 ==========
export function getUserById(id) {
  return one('SELECT * FROM users WHERE id = ?', id);
}

export function getUserByUsername(username) {
  return one('SELECT * FROM users WHERE username = ?', String(username || '').toLowerCase());
}

export function getAllUsers() {
  return many('SELECT * FROM users ORDER BY role_level DESC, created_at');
}

export function createUser(data) {
  const result = write(
    `INSERT INTO users (username, password_hash, display_name, role_level, position, position2, gender, student_id)
     VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
    String(data.username || '').toLowerCase(),
    hashPassword(data.password),
    data.displayName,
    data.roleLevel || 0,
    data.position || null,
    data.position2 || null,
    data.gender || '',
    data.studentId || ''
  );
  return getUserById(Number(result.lastInsertRowid));
}

export function updateUser(id, data) {
  const allowed = [
    'display_name', 'role_level', 'position', 'position2', 'gender',
    'signature', 'birthday', 'avatar', 'online', 'last_seen_at',
    'first_login', 'show_signature', 'show_birthday', 'anon_code',
    'password_hash', 'student_id',
  ];
  const sets = [];
  const values = [];
  for (const [key, value] of Object.entries(data || {})) {
    if (allowed.includes(key) && value !== undefined) {
      sets.push(`${key} = ?`);
      values.push(value);
    }
  }
  if (!sets.length) return getUserById(id);
  write(`UPDATE users SET ${sets.join(', ')} WHERE id = ?`, ...values, id);
  return getUserById(id);
}

export function deleteUser(id) {
  write('DELETE FROM users WHERE id = ?', id);
}

export function countByPosition(position) {
  const row = one('SELECT COUNT(*) AS count FROM users WHERE position = ? AND first_login = 0', position);
  return row?.count || 0;
}

// ========== 会话与刷新令牌 ==========
export function createSession(user) {
  return {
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
    online: Boolean(user.online),
    lastSeenAt: user.last_seen_at,
    createdAt: user.created_at,
    showSignature: Boolean(user.show_signature),
    showBirthday: Boolean(user.show_birthday),
    anonCode: user.anon_code,
  };
}

export function storeRefreshToken(userId, token, expiresAt) {
  write(
    'INSERT INTO refresh_tokens (user_id, token_hash, expires_at) VALUES (?, ?, ?)',
    userId,
    hashToken(token),
    expiresAt
  );
}

export function verifyRefreshToken(token) {
  const row = one(
    'SELECT * FROM refresh_tokens WHERE token_hash = ? AND revoked = 0 AND expires_at > ?',
    hashToken(token),
    nowStr()
  );
  return row ? getUserById(row.user_id) : null;
}

export function revokeRefreshToken(token) {
  write('UPDATE refresh_tokens SET revoked = 1 WHERE token_hash = ?', hashToken(token));
}

export function revokeAllUserRefreshTokens(userId) {
  write('UPDATE refresh_tokens SET revoked = 1 WHERE user_id = ?', userId);
}

export function cleanExpiredRefreshTokens() {
  write('DELETE FROM refresh_tokens WHERE expires_at <= ?', nowStr());
}

// ========== 设置（KV） ==========
export function getSetting(key) {
  const row = one('SELECT value FROM settings WHERE key = ?', key);
  if (!row) return null;
  try {
    return JSON.parse(row.value);
  } catch {
    return null;
  }
}

export function setSetting(key, value) {
  write(
    'INSERT INTO settings (key, value, updated_at) VALUES (?, ?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at',
    key,
    JSON.stringify(value ?? null),
    nowStr()
  );
}

export function getAllSettings() {
  const result = {};
  for (const row of many('SELECT key, value FROM settings')) {
    try {
      result[row.key] = JSON.parse(row.value);
    } catch {
      result[row.key] = null;
    }
  }
  return result;
}

// ========== 备忘录与作业 ==========
export function getMemos(date) {
  return many('SELECT * FROM memos WHERE date = ?', date);
}

export function getMemo(date, subject) {
  return one('SELECT * FROM memos WHERE date = ? AND subject = ?', date, subject);
}

export function saveMemo(date, subject, content, htmlLegacy = null) {
  tx(() => {
    write(
      `INSERT INTO memos (date, subject, content, html_legacy, updated_at)
       VALUES (?, ?, ?, ?, ?)
       ON CONFLICT(date, subject) DO UPDATE SET
         content = excluded.content,
         html_legacy = excluded.html_legacy,
         updated_at = excluded.updated_at,
         version = version + 1`,
      date,
      subject,
      content,
      htmlLegacy,
      nowStr()
    );
    write(
      'INSERT INTO memo_history (date, subject, content, updated_at) VALUES (?, ?, ?, ?)',
      date,
      subject,
      content,
      nowStr()
    );
  });
  return getMemo(date, subject);
}

export function getMemoHistory(date, subject) {
  return many('SELECT * FROM memo_history WHERE date = ? AND subject = ? ORDER BY updated_at DESC', date, subject);
}

export function getHomeworkDone(date) {
  return many('SELECT * FROM homework_done WHERE date = ?', date);
}

export function toggleHomeworkDone(date, subject, done, items = []) {
  write(
    `INSERT INTO homework_done (date, subject, done, items) VALUES (?, ?, ?, ?)
     ON CONFLICT(date, subject) DO UPDATE SET done = excluded.done, items = excluded.items`,
    date,
    subject,
    done ? 1 : 0,
    JSON.stringify(items || [])
  );
}

export function getLongHomeworks() {
  return many('SELECT * FROM long_homeworks ORDER BY due');
}

export function createLongHomework(subject, content, due, createdBy) {
  const result = write(
    'INSERT INTO long_homeworks (subject, content, due, created_by) VALUES (?, ?, ?, ?)',
    subject,
    content,
    due,
    createdBy
  );
  return one('SELECT * FROM long_homeworks WHERE id = ?', Number(result.lastInsertRowid));
}

export function getLongHomeworkById(id) {
  return one('SELECT * FROM long_homeworks WHERE id = ?', id);
}

export function deleteLongHomework(id) {
  tx(() => {
    write('DELETE FROM long_homework_done WHERE long_id = ?', id);
    write('DELETE FROM long_homeworks WHERE id = ?', id);
  });
}

export function toggleLongHomeworkDone(longId, userId, done) {
  write(
    `INSERT INTO long_homework_done (long_id, user_id, done) VALUES (?, ?, ?)
     ON CONFLICT(long_id, user_id) DO UPDATE SET done = excluded.done`,
    longId,
    userId,
    done ? 1 : 0
  );
}

export function getOverride() {
  return one('SELECT * FROM override_settings ORDER BY date DESC LIMIT 1');
}

export function setOverride(date, days) {
  if (date === null) {
    write('DELETE FROM override_settings');
    return null;
  }
  write(
    'INSERT INTO override_settings (date, days) VALUES (?, ?) ON CONFLICT(date) DO UPDATE SET days = excluded.days',
    date,
    days
  );
  return getOverride();
}

// ========== 附件 ==========
export function saveAttachment(data) {
  write(
    'INSERT INTO attachments (id, date, subject, name, type, size, url, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)',
    data.id,
    data.date,
    data.subject,
    data.name,
    data.type,
    data.size,
    data.url,
    data.expiresAt || null
  );
  return data;
}

export function getAttachments(date, subject) {
  return many('SELECT * FROM attachments WHERE date = ? AND subject = ?', date, subject);
}

export function deleteAttachment(id) {
  write('DELETE FROM attachments WHERE id = ?', id);
}

export function updateAttachmentExpiry(id, expiresAt) {
  write('UPDATE attachments SET expires_at = ? WHERE id = ?', expiresAt, id);
}

// ========== 课程表 ==========
export function getTimetable() {
  return many('SELECT * FROM timetable ORDER BY day_of_week, start_time');
}

export function saveTimetable(entries) {
  const rows = Array.isArray(entries) ? entries : [];
  const existingIds = new Set(getTimetable().map((row) => row.id));
  const keptIds = new Set();

  tx(() => {
    for (const entry of rows) {
      const id = Number.parseInt(entry.id, 10);
      const values = [entry.dayOfWeek, entry.start, entry.end, entry.name, entry.kind];
      if (Number.isInteger(id) && id > 0 && !keptIds.has(id)) {
        if (existingIds.has(id)) {
          write(
            'UPDATE timetable SET day_of_week = ?, start_time = ?, end_time = ?, name = ?, kind = ? WHERE id = ?',
            ...values,
            id
          );
        } else {
          write(
            'INSERT INTO timetable (id, day_of_week, start_time, end_time, name, kind) VALUES (?, ?, ?, ?, ?, ?)',
            id,
            ...values
          );
        }
        keptIds.add(id);
      } else {
        write(
          'INSERT INTO timetable (day_of_week, start_time, end_time, name, kind) VALUES (?, ?, ?, ?, ?)',
          ...values
        );
      }
    }

    // 先清引用被删条目的换课记录，再删条目（外键约束）
    for (const id of existingIds) {
      if (keptIds.has(id)) continue;
      write('DELETE FROM swaps WHERE entry_a_id = ? OR entry_b_id = ?', id, id);
      write('DELETE FROM timetable WHERE id = ?', id);
    }
  });

  return getTimetable();
}

export function getSwaps() {
  return many('SELECT * FROM swaps ORDER BY created_at DESC');
}

export function createSwap(entryAId, entryBId, mode, weekStart, createdBy) {
  const result = write(
    'INSERT INTO swaps (entry_a_id, entry_b_id, mode, week_start, created_by) VALUES (?, ?, ?, ?, ?)',
    entryAId,
    entryBId,
    mode,
    weekStart || null,
    createdBy
  );
  return one('SELECT * FROM swaps WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteSwap(id) {
  write('DELETE FROM swaps WHERE id = ?', id);
}

export function getHolidays() {
  return many('SELECT * FROM holidays ORDER BY date');
}

export function saveHolidays(holidays) {
  tx(() => {
    write('DELETE FROM holidays');
    for (const holiday of holidays) {
      write(
        'INSERT INTO holidays (date, name, is_workday) VALUES (?, ?, ?)',
        holiday.date,
        holiday.name,
        holiday.isWorkday ? 1 : 0
      );
    }
  });
  return getHolidays();
}

export function getCurrentCourseState() {
  const simulateDay = Number(getSetting('scheduleSimulateDay') || 0);
  return computeCourseState(getTimetable(), { simulateDay }, new Date());
}

// ========== 消息中心 ==========
export function getMessageThreads(userId) {
  const viewerId = Number(userId);
  // participant_ids 是 JSON 数字数组：LIKE 会串号，班级量级直接精确过滤
  return many('SELECT * FROM message_threads ORDER BY last_message_at DESC')
    .filter((row) => parseJson(row.participant_ids, []).map(Number).includes(viewerId))
    .map((row) => ({
      ...row,
      last_message: dmCrypto.decrypt(row.last_message, `thread:${row.id}:last`),
    }));
}

export function getThreadMessages(threadId) {
  return many('SELECT * FROM messages WHERE thread_id = ? ORDER BY created_at', threadId).map((row) => ({
    ...row,
    text: dmCrypto.decrypt(row.text, `msg:${row.id}:text`),
  }));
}

export function sendMessage(threadId, senderId, senderName, text, anonymous, links = [], device = null) {
  const id = crypto.randomUUID();
  const plain = String(text ?? '');

  tx(() => {
    write(
      'INSERT INTO messages (id, thread_id, sender_id, sender_name, text, anonymous, links, device, created_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)',
      id,
      threadId,
      senderId,
      senderName,
      dmCrypto.encrypt(plain, `msg:${id}:text`),
      anonymous ? 1 : 0,
      JSON.stringify(links || []),
      JSON.stringify(device),
      nowStr()
    );
    write(
      'UPDATE message_threads SET last_message = ?, last_message_at = ? WHERE id = ?',
      dmCrypto.encrypt(plain, `thread:${threadId}:last`),
      nowStr(),
      threadId
    );
  });

  const row = one('SELECT * FROM messages WHERE id = ?', id);
  return row ? { ...row, text: plain } : row;
}

export function createThread(participantIds, anonymous = false) {
  const ids = [...new Set((Array.isArray(participantIds) ? participantIds : []).map(Number).filter(Number.isInteger))].sort(
    (a, b) => a - b
  );
  if (ids.length < 2) throw new Error('会话至少需要两位参与者');

  const key = ids.join('-');
  const existing = one('SELECT * FROM message_threads WHERE thread_key = ? LIMIT 1', key);
  if (existing) return existing.id;

  const id = crypto.randomUUID();
  write(
    'INSERT INTO message_threads (id, thread_key, participant_ids, anonymous, created_at) VALUES (?, ?, ?, ?, ?)',
    id,
    key,
    JSON.stringify(ids),
    anonymous ? 1 : 0,
    nowStr()
  );
  return id;
}

export function deleteThread(threadId, userId) {
  const thread = getMessageThread(threadId);
  if (!thread) return false;

  const participants = parseJson(thread.participant_ids, []);
  if (!participants.map(Number).includes(Number(userId))) throw new Error('无权删除该会话');

  tx(() => {
    write('DELETE FROM messages WHERE thread_id = ?', threadId);
    write('DELETE FROM message_threads WHERE id = ?', threadId);
  });
  return true;
}

export function blockThread() {
  return true;
}

export function getFriends(userId) {
  return getAllUsers()
    .filter((user) => user.id !== userId)
    .map((user) => ({
      id: user.id,
      name: user.display_name,
      nickname: user.nickname || '',
      position: user.position,
      avatar: user.avatar,
      online: Boolean(user.online),
      lastSeenAt: user.last_seen_at,
      mutual: true,
      isFriend: true,
    }));
}

export function getMessageThread(id) {
  return one('SELECT * FROM message_threads WHERE id = ?', id);
}

// ========== 留言墙 ==========
export function getWallPosts() {
  return many('SELECT * FROM wall_posts ORDER BY created_at DESC');
}

export function getWallPost(id) {
  const post = one('SELECT * FROM wall_posts WHERE id = ?', id);
  if (post) post.replies = many('SELECT * FROM wall_replies WHERE post_id = ? ORDER BY created_at', id);
  return post;
}

export function createWallPost(authorId, authorName, content, anonymous, links = [], device = null) {
  const result = write(
    'INSERT INTO wall_posts (author_id, author_name, content, anonymous, links, device) VALUES (?, ?, ?, ?, ?, ?)',
    authorId,
    authorName,
    content,
    anonymous ? 1 : 0,
    JSON.stringify(links || []),
    JSON.stringify(device)
  );
  return one('SELECT * FROM wall_posts WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteWallPost(id) {
  tx(() => {
    write('DELETE FROM wall_replies WHERE post_id = ?', id);
    write('DELETE FROM wall_posts WHERE id = ?', id);
  });
}

export function getWallReply(replyId) {
  return one('SELECT * FROM wall_replies WHERE id = ?', replyId);
}

export function createWallReply(postId, authorId, authorName, content, anonymous, links = [], device = null) {
  const result = write(
    'INSERT INTO wall_replies (post_id, author_id, author_name, content, anonymous, links, device) VALUES (?, ?, ?, ?, ?, ?, ?)',
    postId,
    authorId,
    authorName,
    content,
    anonymous ? 1 : 0,
    JSON.stringify(links || []),
    JSON.stringify(device)
  );
  return one('SELECT * FROM wall_replies WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteWallReply(postId, replyId) {
  write('DELETE FROM wall_replies WHERE id = ? AND post_id = ?', replyId, postId);
}

// ========== 公告 ==========
export function getAnnouncements() {
  return many('SELECT * FROM announcements ORDER BY created_at DESC');
}

export function createAnnouncement(title, content, expiresAt, level, createdBy, attachments = []) {
  const result = write(
    'INSERT INTO announcements (title, content, expires_at, level, created_by, attachments) VALUES (?, ?, ?, ?, ?, ?)',
    title,
    content,
    expiresAt || null,
    level,
    createdBy,
    JSON.stringify(attachments || [])
  );
  return one('SELECT * FROM announcements WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteAnnouncement(id) {
  write('DELETE FROM announcements WHERE id = ?', id);
}

export function saveAnnouncementAttachment(announcementId, attachment) {
  return attachment;
}

// ========== 生日 ==========
export function getBirthdayUsers() {
  return getAllUsers()
    .filter((user) => user.birthday)
    .map((user) => ({
      id: user.id,
      name: user.display_name,
      birthday: user.birthday,
      wish: null,
      wishAnonymous: false,
    }));
}

export function addBirthdayWish(userId, text, anonymous) {
  const result = write(
    'INSERT INTO birthday_wishes (user_id, text, anonymous) VALUES (?, ?, ?)',
    userId,
    text,
    anonymous ? 1 : 0
  );
  return one('SELECT * FROM birthday_wishes WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteBirthdayWish(userId) {
  write('DELETE FROM birthday_wishes WHERE user_id = ?', userId);
}

// ========== 值日 ==========
export function getDutySchedule() {
  return { entries: many('SELECT * FROM duty_entries ORDER BY date'), cycleStart: '', cycleDays: 7 };
}

export function saveDutySchedule(entries) {
  tx(() => {
    write('DELETE FROM duty_entries');
    for (const entry of entries || []) {
      write(
        'INSERT INTO duty_entries (date, user_id, user_name, position) VALUES (?, ?, ?, ?)',
        entry.date,
        entry.userId,
        entry.userName,
        entry.position || null
      );
    }
  });
  return getDutySchedule();
}

// ========== 班费 / 财务 ==========
export function getFundRecords() {
  return many('SELECT * FROM fund_records ORDER BY date DESC');
}

export function createFundRecord(date, type, amount, desc, createdBy, attachments = []) {
  const result = write(
    'INSERT INTO fund_records (date, type, amount, desc, created_by, attachments) VALUES (?, ?, ?, ?, ?, ?)',
    date,
    type,
    amount,
    desc,
    createdBy,
    JSON.stringify(attachments || [])
  );
  return one('SELECT * FROM fund_records WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteFundRecord(id) {
  write('DELETE FROM fund_records WHERE id = ?', id);
}

export function getFundRecord(id) {
  return one('SELECT * FROM fund_records WHERE id = ?', id);
}

export function getFinanceRecords() {
  return many('SELECT * FROM finance_records ORDER BY date DESC');
}

export function createFinanceRecord(date, type, amount, desc, createdBy, attachments = []) {
  const result = write(
    'INSERT INTO finance_records (date, type, amount, desc, created_by, attachments) VALUES (?, ?, ?, ?, ?, ?)',
    date,
    type,
    amount,
    desc,
    createdBy,
    JSON.stringify(attachments || [])
  );
  return one('SELECT * FROM finance_records WHERE id = ?', Number(result.lastInsertRowid));
}

export function deleteFinanceRecord(id) {
  write('DELETE FROM finance_records WHERE id = ?', id);
}

export function getFinanceRecord(id) {
  return one('SELECT * FROM finance_records WHERE id = ?', id);
}

// ========== 投票 ==========
export function getVotes() {
  return many('SELECT * FROM votes ORDER BY created_at DESC');
}

export function getVote(id) {
  const vote = one('SELECT * FROM votes WHERE id = ?', id);
  if (vote) vote.options = parseJson(vote.options, []);
  return vote;
}

export function createVote(title, options, type, anonymous, deadline, createdBy) {
  const result = write(
    'INSERT INTO votes (title, options, type, anonymous, deadline, created_by) VALUES (?, ?, ?, ?, ?, ?)',
    title,
    JSON.stringify(options || []),
    type,
    anonymous ? 1 : 0,
    deadline,
    createdBy
  );
  return getVote(Number(result.lastInsertRowid));
}

export function vote(voteId, userId, optionIds) {
  write(
    `INSERT INTO vote_records (vote_id, user_id, option_ids) VALUES (?, ?, ?)
     ON CONFLICT(vote_id, user_id) DO UPDATE SET option_ids = excluded.option_ids`,
    voteId,
    userId,
    JSON.stringify(optionIds || [])
  );
  return getVote(voteId);
}

export function getVoteResults(voteId) {
  const vote = getVote(voteId);
  if (!vote) return null;

  const records = many('SELECT * FROM vote_records WHERE vote_id = ?', voteId);
  const counts = new Map();
  for (const record of records) {
    for (const optionId of parseJson(record.option_ids, [])) {
      counts.set(optionId, (counts.get(optionId) || 0) + 1);
    }
  }

  vote.options = (Array.isArray(vote.options) ? vote.options : []).map((option) => ({
    ...option,
    count: counts.get(option.id) || 0,
  }));

  return { vote, totalVotes: records.length };
}

export function getVoteRecord(voteId, userId) {
  return one('SELECT * FROM vote_records WHERE vote_id = ? AND user_id = ?', voteId, userId);
}

// ========== 活动接龙 ==========
export function getActivities() {
  return many('SELECT * FROM activities ORDER BY created_at DESC');
}

export function getActivity(id) {
  return one('SELECT * FROM activities WHERE id = ?', id);
}

export function createActivity(data) {
  const result = write(
    `INSERT INTO activities (title, desc, limit_count, deadline, hot, participants, created_by, closed)
     VALUES (?, ?, ?, ?, ?, '[]', ?, 0)`,
    data.title,
    data.desc || '',
    data.limit ?? null,
    data.deadline || '',
    data.hot ? 1 : 0,
    data.createdBy
  );
  return getActivity(Number(result.lastInsertRowid));
}

export function joinActivity(id, userId, userName, position) {
  const activity = getActivity(id);
  if (!activity) return null;

  const participants = parseJson(activity.participants, []);
  if (participants.some((item) => Number(item.userId) === Number(userId))) return activity;

  const limit = Number(activity.limit_count || 0);
  if (limit > 0 && participants.length >= limit) throw new Error('报名人数已满');

  participants.push({ id: userId, userId, userName, position, joinedAt: nowStr(), me: false });
  write('UPDATE activities SET participants = ? WHERE id = ?', JSON.stringify(participants), id);
  return getActivity(id);
}

export function leaveActivity(id, userId) {
  const activity = getActivity(id);
  if (!activity) return null;

  const participants = parseJson(activity.participants, []).filter(
    (item) => Number(item.userId) !== Number(userId)
  );
  write('UPDATE activities SET participants = ? WHERE id = ?', JSON.stringify(participants), id);
  return getActivity(id);
}

export function kickActivity(id, userId) {
  const activity = getActivity(id);
  if (!activity) return null;

  const participants = parseJson(activity.participants, []).filter(
    (item) => Number(item.userId) !== Number(userId) && Number(item.id) !== Number(userId)
  );
  write('UPDATE activities SET participants = ? WHERE id = ?', JSON.stringify(participants), id);
  return getActivity(id);
}

// ========== 班级日历 ==========
export function getCalendarEvents() {
  return many('SELECT * FROM calendar_events ORDER BY start_time');
}

export function createCalendarEvent(event) {
  const result = write(
    'INSERT INTO calendar_events (title, start_time, end_time, all_day, type, desc, color) VALUES (?, ?, ?, ?, ?, ?, ?)',
    event.title,
    event.start,
    event.end,
    event.allDay ? 1 : 0,
    event.type,
    event.desc || null,
    event.color || null
  );
  return getCalendarEvent(Number(result.lastInsertRowid));
}

export function updateCalendarEvent(id, data) {
  const allowed = ['title', 'start_time', 'end_time', 'all_day', 'type', 'desc', 'color'];
  const sets = [];
  const values = [];
  for (const [key, value] of Object.entries(data || {})) {
    if (!allowed.includes(key) || value === undefined) continue;
    sets.push(`${key} = ?`);
    values.push(key === 'all_day' ? (value ? 1 : 0) : value);
  }
  if (!sets.length) return getCalendarEvent(id);
  write(`UPDATE calendar_events SET ${sets.join(', ')} WHERE id = ?`, ...values, id);
  return getCalendarEvent(id);
}

export function getCalendarEvent(id) {
  return one('SELECT * FROM calendar_events WHERE id = ?', id);
}

export function deleteCalendarEvent(id) {
  write('DELETE FROM calendar_events WHERE id = ?', id);
}

// ========== 倒计时 ==========
export function getCountdowns() {
  return many('SELECT * FROM countdowns ORDER BY target_date');
}

export function createCountdown(title, targetDate, color, createdBy) {
  const result = write(
    'INSERT INTO countdowns (title, target_date, color, created_by) VALUES (?, ?, ?, ?)',
    title,
    targetDate,
    color || null,
    createdBy
  );
  return getCountdown(Number(result.lastInsertRowid));
}

export function updateCountdown(id, data) {
  const allowed = ['title', 'target_date', 'color'];
  const sets = [];
  const values = [];
  for (const [key, value] of Object.entries(data || {})) {
    if (!allowed.includes(key) || value === undefined) continue;
    sets.push(`${key} = ?`);
    values.push(value);
  }
  if (!sets.length) return getCountdown(id);
  write(`UPDATE countdowns SET ${sets.join(', ')} WHERE id = ?`, ...values, id);
  return getCountdown(id);
}

export function getCountdown(id) {
  return one('SELECT * FROM countdowns WHERE id = ?', id);
}

export function deleteCountdown(id) {
  write('DELETE FROM countdowns WHERE id = ?', id);
}

// ========== 天气缓存 ==========
export function getWeatherCache(city) {
  const row = one('SELECT payload FROM weather_cache WHERE city = ?', city);
  return row ? parseJson(row.payload, null) : null;
}

export function setWeatherCache(city, payload) {
  write(
    `INSERT INTO weather_cache (city, payload, updated_at) VALUES (?, ?, ?)
     ON CONFLICT(city) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at`,
    city,
    JSON.stringify(payload),
    nowStr()
  );
}

// ========== AI 对话 ==========
export function getAIChats(userId) {
  return many('SELECT * FROM ai_chats WHERE user_id = ? ORDER BY updated_at DESC', userId);
}

export function saveAIChat(id, userId, messages) {
  const existing = one('SELECT id FROM ai_chats WHERE id = ?', id);
  if (existing) {
    write('UPDATE ai_chats SET messages = ?, updated_at = ? WHERE id = ?', JSON.stringify(messages), nowStr(), id);
  } else {
    write(
      'INSERT INTO ai_chats (id, user_id, messages, updated_at) VALUES (?, ?, ?, ?)',
      id,
      userId,
      JSON.stringify(messages),
      nowStr()
    );
  }
}

// ========== 审计日志 ==========
export function addAdminLog(userId, userName, module, action, detail, ip) {
  write(
    'INSERT INTO admin_logs (user_id, user_name, module, action, detail, ip) VALUES (?, ?, ?, ?, ?, ?)',
    userId,
    userName,
    module,
    action,
    detail || '',
    ip || ''
  );
}

export function getAdminLogs(limit = 300) {
  return many('SELECT * FROM admin_logs ORDER BY created_at DESC LIMIT ?', Number(limit) || 300);
}

export function getSystemLogs() {
  return [];
}

export function getBackups() {
  return [];
}

// ========== 统计用查询 ==========
export function getMemosSince(date) {
  return many('SELECT * FROM memos WHERE date >= ? ORDER BY date', date);
}

export function getHomeworkDoneSince(date) {
  return many('SELECT * FROM homework_done WHERE date >= ? ORDER BY date', date);
}

export { getDb, hashPassword, verifyPassword };
