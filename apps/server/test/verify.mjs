// 最小回归测试：起一个独立 DB + 独立端口的服务，走完关键链路。
// 覆盖：登录/刷新、课表保存（有换课记录）、课程状态、悄悄话加密与去重、
//       越权删除、审计日志、安全响应头、登录退避。
//
// 运行：pnpm --filter server test
import { spawn } from 'child_process';
import fs from 'fs';
import os from 'os';
import path from 'path';
import { fileURLToPath } from 'url';
import { DatabaseSync } from 'node:sqlite';

const here = path.dirname(fileURLToPath(import.meta.url));
const serverDir = path.resolve(here, '..');
const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'class-portal-test-'));
const dbPath = path.join(tmpDir, 'test.db');
const port = Number(process.env.TEST_PORT || 3121);
const base = `http://127.0.0.1:${port}/api`;

const ADMIN_PASSWORD = 'DevPassword123!';
const env = {
  ...process.env,
  DB_PATH: dbPath,
  PORT: String(port),
  NODE_ENV: 'test',
  SEED_ADMIN_PASSWORD: ADMIN_PASSWORD,
  SEED_DEMO_DATA: '1',
};

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const results = [];

function record(name, ok, detail = '') {
  results.push({ name, ok });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ' — ' + detail : ''}`);
}

function runNode(script, waitForExit = true) {
  const child = spawn(process.execPath, [script], { cwd: serverDir, env, stdio: 'pipe' });
  let output = '';
  child.stdout.on('data', (d) => (output += d.toString()));
  child.stderr.on('data', (d) => (output += d.toString()));
  if (!waitForExit) return { child, getOutput: () => output };
  return new Promise((resolve) => child.on('exit', (code) => resolve({ code, output })));
}

async function waitForServer(server) {
  for (let i = 0; i < 80; i += 1) {
    try {
      const res = await fetch(`${base}/health`);
      if (res.ok) return;
    } catch {
      /* retry */
    }
    await sleep(250);
  }
  throw new Error('服务未启动\n' + server.getOutput());
}

async function readDbTexts() {
  const db = new DatabaseSync(dbPath, { readOnly: true });
  const rows = db.prepare('SELECT text FROM messages').all().map((row) => String(row.text));
  db.close();
  return rows;
}

async function main() {
  const seed = await runNode('src/seed.js');
  if (seed.code !== 0) throw new Error('seed 失败\n' + seed.output);

  const server = runNode('src/index.js', false);
  await waitForServer(server);

  // 1. 登录 + 会话续期
  const loginRes = await fetch(`${base}/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: 'admin', password: ADMIN_PASSWORD, remember: true }),
  });
  const login = await loginRes.json();
  record('登录成功', loginRes.ok);
  record('refreshToken 为字符串', typeof login.refreshToken === 'string');

  const refreshRes = await fetch(`${base}/auth/refresh`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ refreshToken: login.refreshToken }),
  });
  const refreshed = await refreshRes.json();
  record('refresh 换发新 token', refreshRes.ok && typeof refreshed.token === 'string');

  const secondRefresh = await fetch(`${base}/auth/refresh`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ refreshToken: refreshed.refreshToken }),
  });
  record('连续刷新不撞唯一约束', secondRefresh.ok);

  const auth = { 'content-type': 'application/json', authorization: `Bearer ${refreshed.token}` };

  // 2. 课表 + 换课 + 保存（外键约束回归）
  await fetch(`${base}/timetable`, {
    method: 'PUT',
    headers: auth,
    body: JSON.stringify({
      timetable: [
        { dayOfWeek: 1, start: '08:00', end: '08:45', name: '数学', kind: 'class' },
        { dayOfWeek: 1, start: '08:55', end: '09:40', name: '语文', kind: 'class' },
      ],
    }),
  });
  const entries = (await (await fetch(`${base}/timetable`, { headers: auth })).json()).timetable || [];
  record('课表写入 2 节', entries.length === 2, `${entries.length} 节`);

  const swapRes = await fetch(`${base}/timetable/swaps`, {
    method: 'POST',
    headers: auth,
    body: JSON.stringify({ entryAId: entries[0].id, entryBId: entries[1].id, mode: 'temp' }),
  });
  record('创建换课记录', swapRes.ok);

  const saveRes = await fetch(`${base}/timetable`, {
    method: 'PUT',
    headers: auth,
    body: JSON.stringify({ timetable: entries }),
  });
  record('有换课记录时保存课表不报错', saveRes.ok, `status=${saveRes.status}`);

  const state = await (await fetch(`${base}/timetable/state`, { headers: auth })).json();
  record('课程状态字段合法', ['class', 'break', 'before', 'done', 'none'].includes(state.statusKey), state.statusKey);

  // 3. 悄悄话：去重 + 加密 + 解密
  const contacts = (await (await fetch(`${base}/messages/contacts`, { headers: auth })).json()).users || [];
  if (contacts.length) {
    const send = () =>
      fetch(`${base}/messages`, {
        method: 'POST',
        headers: auth,
        body: JSON.stringify({ to: contacts[0].id, text: '回归测试消息', anonymous: false }),
      }).then((r) => r.json());

    const first = await send();
    const second = await send();
    record('同一对用户复用会话', first.thread === second.thread);

    const thread = await (await fetch(`${base}/messages/thread/${first.thread}`, { headers: auth })).json();
    record('消息读回为明文', (thread.messages || []).some((m) => m.text === '回归测试消息'));

    const texts = await readDbTexts();
    record('数据库内为密文', texts.length > 0 && texts.every((t) => t.startsWith('enc:v1:')), `${texts.length} 条`);
  } else {
    record('悄悄话用例', false, '缺少演示账号');
  }

  // 4. 越权删除
  const post = (await (
    await fetch(`${base}/wall`, {
      method: 'POST',
      headers: auth,
      body: JSON.stringify({ content: '归属校验测试', anonymous: false }),
    })
  ).json()).post;

  const studentRes = await fetch(`${base}/login`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username: 'student', password: 'DevStudent123!' }),
  });
  if (studentRes.ok) {
    const studentToken = (await studentRes.json()).token;
    const delRes = await fetch(`${base}/wall/${post.id}`, {
      method: 'DELETE',
      headers: { authorization: `Bearer ${studentToken}` },
    });
    record('学生不能删除他人留言', delRes.status === 403, `status=${delRes.status}`);
  } else {
    record('学生不能删除他人留言', false, 'student 账号缺失');
  }

  // 5. 审计日志 / 安全头 / 退避
  const logs = (await (await fetch(`${base}/admin/logs?limit=20`, { headers: auth })).json()).logs || [];
  record('审计日志已写入', logs.length > 0, `${logs.length} 条`);

  const health = await fetch(`${base}/health`);
  record('安全响应头存在', health.headers.get('x-content-type-options') === 'nosniff');

  let gated = false;
  for (let i = 0; i < 8; i += 1) {
    const bad = await fetch(`${base}/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ username: 'bruteforce-probe', password: 'wrong' }),
    });
    if (bad.status === 429) {
      gated = true;
      break;
    }
    await sleep(650);
  }
  record('连续失败触发退避', gated);

  server.child.kill();
}

main()
  .catch((error) => {
    console.error('回归测试异常：', error.message);
    process.exitCode = 1;
  })
  .finally(async () => {
    await sleep(300);
    fs.rmSync(tmpDir, { recursive: true, force: true });
    const failed = results.filter((r) => !r.ok);
    console.log(`\n结果：${results.length - failed.length}/${results.length} 通过`);
    if (failed.length) {
      console.log('失败项：' + failed.map((f) => f.name).join('、'));
      process.exitCode = 1;
    }
  });
