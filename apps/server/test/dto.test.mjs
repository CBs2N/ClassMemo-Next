// DTO 契约单测：锁定"哪些字段会被改写"，防止再退化成隐式启发式
import assert from 'node:assert/strict';
import fs from 'fs';
import os from 'os';
import path from 'path';
import test, { after, before } from 'node:test';

const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'dto-test-'));
process.env.DB_PATH = path.join(tmpDir, 'dto.db');

const { initDatabase, closeDatabase } = await import('../src/db/init.js');
const { toCamelCaseDto } = await import('../src/http/dto.js');
const store = await import('../src/db/store.js');

before(() => {
  initDatabase();
  store.createUser({ username: 'p1', password: 'pass1234', displayName: '甲', roleLevel: 0 });
});

after(() => {
  closeDatabase();
  fs.rmSync(tmpDir, { recursive: true, force: true });
});

test('列名别名映射', () => {
  const dto = toCamelCaseDto({
    start_time: '08:00',
    end_time: '08:45',
    limit_count: 5,
    participant_ids: '[1]',
    last_message_at: '2026-01-01',
    week_start: '2026-01-05',
  });
  assert.equal(dto.start, '08:00');
  assert.equal(dto.end, '08:45');
  assert.equal(dto.limit, 5);
  assert.equal(dto.updatedAt, '2026-01-01');
  assert.equal(dto.weekStart, '2026-01-05');
  assert.ok(Array.isArray(dto.participants));
});

test('布尔列 0/1 → boolean', () => {
  const dto = toCamelCaseDto({ anonymous: 1, all_day: 0, done: true, online: 0 });
  assert.equal(dto.anonymous, true);
  assert.equal(dto.allDay, false);
  assert.equal(dto.done, true);
  assert.equal(dto.online, false);
});

test('未声明的字段不被解析（防隐式改写）', () => {
  const dto = toCamelCaseDto({
    title: '[not json at all',
    remark: '{"a":1}',
    signature: '["x"]',
    plain: '{"type":"doc","content":[]}',
  });
  assert.equal(dto.title, '[not json at all');
  assert.equal(dto.remark, '{"a":1}');
  assert.equal(dto.signature, '["x"]');
  assert.equal(dto.plain, '{"type":"doc","content":[]}');
});

test('JSON 列解析为结构体', () => {
  const dto = toCamelCaseDto({
    links: '[]',
    items: '[{"id":1,"text":"数学","done":true}]',
    device: 'null',
    attachments: '[{"id":"a","name":"x.png"}]',
  });
  assert.deepEqual(dto.links, []);
  assert.equal(dto.items[0].done, true);
  assert.equal(dto.device, null);
  assert.equal(dto.attachments[0].name, 'x.png');
});

test('content 仅解析 TipTap 文档', () => {
  const doc = { type: 'doc', content: [{ type: 'paragraph' }] };
  assert.deepEqual(toCamelCaseDto({ content: JSON.stringify(doc) }).content, doc);
  assert.equal(toCamelCaseDto({ content: '普通文本作业' }).content, '普通文本作业');
  assert.equal(toCamelCaseDto({ content: '{"foo":1}' }).content, '{"foo":1}');
});

test('消息会话：参与者展开 + 预览对象化 + unreadCount', () => {
  const dto = toCamelCaseDto({
    id: 't1',
    participant_ids: '[1, 2]',
    last_message: '你好',
    last_message_at: '2026-01-01 10:00',
    anonymous: 0,
  });
  assert.equal(dto.participants[0].name, '甲');
  assert.equal(dto.participants[0].me, false);
  assert.deepEqual(dto.lastMessage, { id: 0, text: '你好', createdAt: '' });
  assert.equal(dto.unreadCount, 0);
});

test('投票选项归一化', () => {
  const dto = toCamelCaseDto({ options: '["A","B"]' });
  assert.deepEqual(dto.options, [
    { id: 1, text: 'A', count: 0, users: [] },
    { id: 2, text: 'B', count: 0, users: [] },
  ]);
});

test('错误响应原样透传', () => {
  const dto = toCamelCaseDto({ error: '账号或密码错误', code: 'UNAUTHORIZED' });
  assert.deepEqual(dto, { error: '账号或密码错误', code: 'UNAUTHORIZED' });
});

test('嵌套数组递归转换', () => {
  const dto = toCamelCaseDto([{ created_at: 'x', is_workday: 1 }]);
  assert.equal(dto[0].createdAt, 'x');
  assert.equal(dto[0].isWorkday, true);
});
