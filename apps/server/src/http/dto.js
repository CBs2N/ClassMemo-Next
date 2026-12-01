// 响应契约层：把数据库行（snake_case）转换为前端类型（camelCase）。
//
// 设计原则（上一版的问题：任何"看起来像 JSON 的字符串"都会被改写）：
//   1. 键名转换有固定别名表 + 统一兜底，只改名字。
//   2. 值转换必须命中下面的显式白名单，**未列出的字段一律原样透传**。
//   3. 每个规则都能在 test/dto.test.mjs 里找到对应用例。
import { getAllUsers } from '../db/store.js';

const COLUMN_ALIASES = {
  start_time: 'start',
  end_time: 'end',
  limit_count: 'limit',
  participant_ids: 'participants',
  last_message_at: 'updatedAt',
  last_message: 'lastMessage',
  memo_date: 'date',
};

/** 以 JSON 文本存储的列：解析失败则原样返回 */
const JSON_FIELDS = new Set([
  'links',
  'items',
  'attachments',
  'messages',
  'customLinks',
  'tagIds',
  'device',
]);

/** SQLite 用 0/1 存储的布尔列 */
const BOOLEAN_FIELDS = new Set([
  'isWorkday',
  'anonymous',
  'read',
  'done',
  'allDay',
  'hot',
  'closed',
  'online',
  'showSignature',
  'showBirthday',
  'firstLogin',
  'enabled',
  'isAdmin',
]);

function camelize(key) {
  return COLUMN_ALIASES[key] || key.replace(/[_-]([a-z])/g, (_, letter) => letter.toUpperCase());
}

function isPlainObject(value) {
  return Object.prototype.toString.call(value) === '[object Object]';
}

function toBoolean(value) {
  if (value === null || typeof value === 'object') return value;
  return value === true || value === 1 || value === '1';
}

function decodeJson(value) {
  if (typeof value !== 'string') return value;
  try {
    return JSON.parse(value);
  } catch {
    return value;
  }
}

/** 只有 TipTap 文档（{"type":"doc",...}）才解析，其余文本原样保留 */
function decodeRichText(value) {
  if (typeof value !== 'string') return value;
  const trimmed = value.trim();
  if (!trimmed.startsWith('{')) return value;
  try {
    const parsed = JSON.parse(trimmed);
    return parsed && parsed.type === 'doc' ? parsed : value;
  } catch {
    return value;
  }
}

function normalizeParticipants(value, viewerId) {
  if (!Array.isArray(value)) return value;
  const users = getAllUsers();
  return value.map((participant) => {
    if (typeof participant === 'number') {
      const user = users.find((candidate) => candidate.id === participant);
      return {
        id: participant,
        userId: participant,
        name: user?.display_name || `用户${participant}`,
        username: user?.username || '',
        displayName: user?.display_name || `用户${participant}`,
        avatar: user?.avatar || '',
        online: Boolean(user?.online),
        lastSeenAt: user?.last_seen_at || '',
        me: participant === viewerId,
      };
    }
    return {
      ...participant,
      name: participant.name || participant.userName || participant.display_name || '',
      me: participant.me ?? (participant.userId === viewerId || participant.id === viewerId),
    };
  });
}

function normalizeOptions(value) {
  if (!Array.isArray(value)) return value;
  return value.map((option, index) =>
    typeof option === 'string'
      ? { id: index + 1, text: option, count: 0, users: [] }
      : { ...option, count: option.count || 0 }
  );
}

function normalizeValue(key, value, viewerId) {
  switch (key) {
    case 'participants':
      return normalizeParticipants(decodeJson(value), viewerId);
    case 'options':
      return normalizeOptions(decodeJson(value));
    case 'content':
      return decodeRichText(value);
    case 'lastMessage':
      // 列表预览存的是纯文本，前端类型要求 Message 对象
      return typeof value === 'string' ? { id: 0, text: value, createdAt: '' } : value;
    default:
      if (JSON_FIELDS.has(key)) return decodeJson(value);
      if (BOOLEAN_FIELDS.has(key)) return toBoolean(value);
      return value;
  }
}

export function toCamelCaseDto(value, viewerId = 0) {
  if (Array.isArray(value)) return value.map((item) => toCamelCaseDto(item, viewerId));
  if (!isPlainObject(value)) return value;

  const output = {};
  for (const [rawKey, rawValue] of Object.entries(value)) {
    const key = camelize(rawKey);
    output[key] = toCamelCaseDto(normalizeValue(key, rawValue, viewerId), viewerId);
  }

  if ('participant_ids' in value && output.unreadCount === undefined) {
    output.unreadCount = 0;
  }
  return output;
}

export function responseDtoMiddleware(req, res, next) {
  const originalJson = res.json.bind(res);
  res.json = (body) => originalJson(toCamelCaseDto(body, req.user?.userId ?? 0));
  next();
}

export function toUserDto(user) {
  if (!user) return null;
  return toCamelCaseDto(user);
}
