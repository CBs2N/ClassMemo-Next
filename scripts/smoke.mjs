#!/usr/bin/env node
/* 冒烟测试：起一个隔离实例，把关键接口挨个打一遍。
 *
 * 用法：
 *   SMOKE_PASSWORD=<口令> SMOKE_HASH=<对应散列> node scripts/smoke.mjs
 *   MEMO_RUST_BIN=<path> 可指定后端二进制；测试凭据没有默认值
 *
 * 隔离实例：数据写到临时目录，绝不碰生产数据。
 */
import { spawn } from 'child_process';
import { randomBytes } from 'crypto';
import { mkdtempSync, mkdirSync, writeFileSync, rmSync, statSync, readdirSync } from 'fs';
import { join, resolve } from 'path';
import { fileURLToPath } from 'url';
import { existsSync } from 'fs';

const PORT = Number(process.env.SMOKE_PORT || 3971);
const BASE = `http://127.0.0.1:${PORT}`;
// 用 fileURLToPath 而不是 pathname —— 后者会把中文路径变成百分号编码
const ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)));

const BIN = process.env.MEMO_RUST_BIN
  || join(ROOT, 'target', 'cargo', 'release', process.platform === 'win32' ? 'memo-server.exe' : 'memo-server');

if (!existsSync(BIN)) {
  console.error(`找不到后端二进制：${BIN}`);
  console.error('先构建：cd 班级门户重构 && powershell -ExecutionPolicy Bypass -File .\\build.ps1 build --release -p memo-server');
  process.exit(2);
}

// ---- 造一份隔离数据 ----
const TMP_ROOT = join(ROOT, 'build', 'smoke');
mkdirSync(TMP_ROOT, { recursive: true });
const TMP = mkdtempSync(join(TMP_ROOT, 'run-'));
const PW = process.env.SMOKE_PASSWORD || '';
const HASH = process.env.SMOKE_HASH || '';
if (!PW || !HASH) {
  console.error('必须设置 SMOKE_PASSWORD 和 SMOKE_HASH，且二者必须对应同一测试口令。');
  process.exit(2);
}

function mkUser(id, username, name, level, position, firstLogin = 0) {
  return {
    id, username, display_name: name, student_id: String(id).padStart(2, '0'),
    password_hash: HASH, role_level: level, position, first_login: firstLogin,
    created_at: '2026/1/1 00:00:00',
  };
}

writeFileSync(join(TMP, 'store.json'), JSON.stringify({
  users: [
    mkUser(1, 'elec01', '电教', 2, '电教委员'),
    mkUser(2, 'stu01', '同学', 0, '我不是以上职位'),
  ],
  memos: [], audit_log: [], sessions: [], announcements: [], finances: [], funds: [],
  votes: [], wall: [], messages: [], activities: [], homeworkDone: [], wallReplies: [],
  birthdayWishes: [], settings: {}, seq: { users: 2 },
}, null, 2));

// ---- 起服务 ----
const child = spawn(BIN, [], {
  // 用 ASCII 临时目录当 cwd —— Windows 上从含中文的目录 spawn 子进程容易出幺蛾子
  cwd: TMP,
  env: {
    ...process.env,
    DB_PATH: join(TMP, 'store.json'),
    PORT: String(PORT),
    SESSION_SECRET: randomBytes(32).toString('hex'),
    PUBLIC_DIR: join(TMP, 'no-public'),
  },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let srvLog = '';
child.stdout.on('data', d => { srvLog += d.toString(); });
child.stderr.on('data', d => { srvLog += d.toString(); });

const sleep = ms => new Promise(r => setTimeout(r, ms));

let cookie = '';
async function call(method, path, body) {
  const headers = {};
  if (cookie) headers.Cookie = cookie;
  if (body !== undefined) headers['Content-Type'] = 'application/json';
  const res = await fetch(BASE + path, {
    method, headers, body: body === undefined ? undefined : JSON.stringify(body),
  });
  const sc = res.headers.getSetCookie ? res.headers.getSetCookie() : [];
  if (sc.length) cookie = sc.map(c => c.split(';')[0]).join('; ');
  const text = await res.text();
  let data;
  try { data = JSON.parse(text); } catch { data = text.slice(0, 200); }
  return { status: res.status, data };
}

let pass = 0, fail = 0;
function check(name, cond, extra) {
  if (cond) { pass++; console.log('  ✓ ' + name); }
  else { fail++; console.log('  ✗ ' + name + (extra !== undefined ? '  → ' + JSON.stringify(extra).slice(0, 300) : '')); }
}

async function waitUp() {
  for (let i = 0; i < 120; i++) {
    try { const r = await fetch(BASE + '/api/meta'); if (r.ok) return true; } catch { }
    await sleep(250);
  }
  return false;
}

(async () => {
  console.log(`冒烟测试：${BIN}\n数据目录：${TMP}\n`);
  if (!await waitUp()) {
    console.error('服务没起来。日志：\n' + srvLog);
    child.kill(); rmSync(TMP, { recursive: true, force: true });
    process.exit(1);
  }

  try {
    console.log('— 存储层（SQLite 迁移 + 增量落盘）—');
    // 启动时应把预置的 store.json 自动导入 classmemo.sqlite3，并保留迁移备份
    check(
      '旧 store.json 已自动迁移到 classmemo.sqlite3',
      existsSync(join(TMP, 'classmemo.sqlite3')),
      readdirSync(TMP)
    );
    check(
      '迁移后保留了 store.json.migrated-* 备份',
      readdirSync(TMP).some((n) => n.startsWith('store.json.migrated-')),
      readdirSync(TMP)
    );
    check(
      'SQLite 文件非空',
      (() => {
        try { return statSync(join(TMP, 'classmemo.sqlite3')).size > 0; } catch { return false; }
      })(),
      null
    );

    console.log('\n— 元信息与登录门禁 —');
    let r = await call('GET', '/api/meta');
    check('/api/meta 返回版本号', r.status === 200 && !!r.data.version, r.data);
    check('/api/meta 返回 12 门学科', r.data.subjects?.length === 12, r.data.subjects);

    r = await call('GET', '/api/me');
    check('/api/me 未登录返回 200 + user:null', r.status === 200 && r.data.user === null, r.data);

    r = await call('GET', '/api/admin/users');
    check('未登录访问 /api/* 被门禁拦下 401', r.status === 401, r);
    check('门禁 401 带 needLogin', r.data.needLogin === true, r.data);

    console.log('\n— 登录 —');
    // 故意用另一个账号试错密码 —— 免得触发退避（连错 n 次后 n×500ms 内不能重试，
    // 这与旧版一致，是有意保留的行为）
    r = await call('POST', '/api/login', { username: 'stu01', password: PW + '-incorrect' });
    check('错误密码返回 401', r.status === 401, r);

    r = await call('POST', '/api/login', { username: 'elec01', password: PW });
    check('正确密码登录成功', r.status === 200 && r.data.ok === true, r.data);
    check('登录返回用户对象', r.data.user?.username === 'elec01', r.data.user);
    check('用户对象是 19 个字段', Object.keys(r.data.user || {}).length === 19, Object.keys(r.data.user || {}));
    check('用户对象字段是 camelCase', r.data.user?.roleLevel === 2 && r.data.user?.firstLogin === false, r.data.user);

    console.log('\n— 登录后的接口 —');
    r = await call('GET', '/api/memo');
    check('/api/memo 返回 12 门学科', Object.keys(r.data.memos || {}).length === 12, Object.keys(r.data.memos || {}));
    check('/api/memo 返回日期', !!r.data.date, r.data);

    r = await call('GET', '/api/today');
    check('/api/today 返回日期', !!r.data.date, r.data);
    const today = r.data.date;

    r = await call('GET', '/api/timetable');
    check('/api/timetable 返回结构', 'timetable' in r.data && 'baseTimetable' in r.data, Object.keys(r.data || {}));

    r = await call('GET', '/api/stats?days=7');
    check('/api/stats 返回 12 行', r.data.stats?.length === 12, r.data.stats?.length);
    check('/api/stats 区间正确', r.data.range?.days === 7, r.data.range);

    r = await call('GET', '/api/stats?days=0');
    check('/api/stats days=0 = 本学期全部', r.data.range?.days === 0, r.data.range);
    r = await call('GET', '/api/stats?days=-1');
    check('/api/stats days=-1 = 所有', r.data.range?.days === -1, r.data.range);

    r = await call('GET', '/api/announcements');
    check('/api/announcements 返回结构', Array.isArray(r.data.announcements), r.data);

    r = await call('GET', '/api/wall');
    check('/api/wall 返回 messages 数组', Array.isArray(r.data.messages), r.data);

    r = await call('GET', '/api/votes');
    check('/api/votes 返回 votes 数组', Array.isArray(r.data.votes), r.data);

    r = await call('GET', '/api/funds');
    check('/api/funds 返回 records', Array.isArray(r.data.records), r.data);

    r = await call('GET', '/api/finance');
    check('/api/finance 返回 summary', !!r.data.summary, r.data);

    r = await call('GET', '/api/activities');
    check('/api/activities 返回 activities', Array.isArray(r.data.activities), r.data);

    r = await call('GET', '/api/holidays');
    check('/api/holidays 返回 holidays', Array.isArray(r.data.holidays), r.data);

    r = await call('GET', '/api/duty');
    check('/api/duty 返回 dutyJobs', Array.isArray(r.data.dutyJobs), r.data);

    r = await call('GET', '/api/positions');
    check('/api/positions 返回职位表', Array.isArray(r.data.positions), r.data);

    r = await call('GET', '/api/admin/users');
    check('/api/admin/users 返回 users', Array.isArray(r.data.users), r.data);

    r = await call('GET', '/api/position-limits');
    check('/api/position-limits 返回 limits', !!r.data.limits, r.data);

    r = await call('GET', '/api/home-layout');
    check('/api/home-layout 返回 blocks', Array.isArray(r.data.blocks), r.data);

    console.log('\n— 写入 —');
    // 读写同一个生效日，避免 UTC 日期、学校 8 点换日或测试跨日造成误报。
    r = await call('POST', '/api/memo', { date: today, subject: '语文', content: '<div>冒烟测试</div>' });
    check('保存作业成功', r.status === 200 && r.data.ok === true, r.data);

    r = await call('GET', '/api/memo?date=' + encodeURIComponent(today));
    check('作业已存下', (r.data.memos?.['语文']?.content || '').includes('冒烟测试'), r.data.memos?.['语文']);

    r = await call('POST', '/api/wall', { content: '冒烟留言' });
    check('发留言成功', r.status === 200 && r.data.ok === true, r.data);

    r = await call('GET', '/api/wall');
    check('留言已存下', (r.data.messages || []).some(m => m.content === '冒烟留言'), r.data.messages);

    r = await call('POST', '/api/votes', { title: '冒烟投票', options: ['A', 'B'] });
    check('建投票成功', r.status === 200 && r.data.ok === true, r.data);

    r = await call('POST', '/api/announcements', { title: '冒烟公告', content: '内容' });
    check('发公告成功', r.status === 200 && r.data.ok === true, r.data);

    console.log('\n— 权限 —');
    r = await call('POST', '/api/logout');
    check('登出成功', r.status === 200 && r.data.ok === true, r.data);
    r = await call('GET', '/api/admin/users');
    check('登出后 401', r.status === 401, r);

    // 换成普通同学登录，验证越权被挡
    cookie = '';
    await sleep(700); // 等退避窗口过去
    r = await call('POST', '/api/login', { username: 'stu01', password: PW });
    check('同学登录成功', r.status === 200, r.data);
    r = await call('GET', '/api/admin/users');
    check('同学访问管理接口 403', r.status === 403 && r.data.error === '权限不足', r);

    r = await call('GET', '/api/position-limits');
    check('同学访问电教委员接口 403', r.status === 403, r);

    console.log('\n— WebSocket —');
    const wsOk = await new Promise(resolve => {
      let settled = false;
      const finish = v => { if (!settled) { settled = true; resolve(v); } };
      try {
        const ws = new WebSocket(BASE + '/ws');
        const t = setTimeout(() => { try { ws.close(); } catch { } finish(false); }, 4000);
        ws.onopen = () => { clearTimeout(t); try { ws.close(); } catch { } finish(true); };
        ws.onerror = () => { clearTimeout(t); finish(false); };
      } catch (e) { finish(false); }
    });
    check('/ws 能建立连接', wsOk);

    console.log('\n— 静态资源 —');
    r = await call('GET', '/downloads/latest.json');
    check('/downloads/latest.json 返回 200', r.status === 200, r.status);

  } catch (e) {
    fail++;
    console.error('测试崩溃：', e);
  }

  console.log(`\n${fail ? '✗' : '✓'} 通过 ${pass} 项，失败 ${fail} 项`);
  child.kill();
  try { rmSync(TMP, { recursive: true, force: true }); } catch { }
  process.exit(fail ? 1 : 0);
})();
