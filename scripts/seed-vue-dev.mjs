#!/usr/bin/env node
/* 本地开发种子数据。
 * 用法：SEED_PASSWORD=<测试口令> SEED_HASH=<对应 bcrypt 散列> node scripts/seed-vue-dev.mjs
 * 明文口令仅用于调用方校验环境配置，不会写入数据文件。
 */
import { mkdirSync, writeFileSync, readdirSync, mkdtempSync } from 'fs';
import { dirname, join, parse, resolve } from 'path';
import { fileURLToPath } from 'url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
let DIR = resolve(process.env.SEED_DATA_DIR || join(ROOT, 'build', 'seed-vue-dev'));
const PASSWORD = process.env.SEED_PASSWORD || '';
const HASH = process.env.SEED_HASH || '';
if (!PASSWORD || !HASH) {
  console.error('必须设置 SEED_PASSWORD 和 SEED_HASH；脚本不会提供或写入默认测试凭据。');
  process.exit(2);
}
if (DIR === ROOT || DIR === parse(DIR).root) {
  console.error('SEED_DATA_DIR 不能是仓库根目录或文件系统根目录。');
  process.exit(2);
}
const NOW = new Date().toISOString();

function mkUser(id, username, name, level, position, extra = {}) {
  return {
    id, username, display_name: name, student_id: String(id).padStart(2, '0'),
    password_hash: HASH, role_level: level, position, first_login: 0,
    annSeen: [], created_at: '2026/1/1 00:00:00', ...extra,
  };
}

// 永远不清空用户给出的路径。重复运行时在独立的子目录创建新一份测试数据。
mkdirSync(DIR, { recursive: true });
if (readdirSync(DIR).length) {
  DIR = mkdtempSync(join(DIR, 'seed-'));
  console.warn('目标目录非空，已保留全部原文件。本次请将 DB_PATH 指向 ' + DIR);
}
mkdirSync(join(DIR, 'uploads'));

const store = {
  users: [
    mkUser(1, 'elec01', '电教', 2, '电教委员'),
    mkUser(2, 'stu01', '同学', 0, '我不是以上职位', { gender: 'male', birthday: '05-20', nickname: '小同', signature: '测试签名' }),
    mkUser(3, 'banz03', '班长', 1, '班长'),
    mkUser(4, 'lao04', '劳动', 0, '劳动委员'),
    // 班主任 = 超管但不是电教委员：用来验证「日志功能维护中」那一档
    mkUser(5, 'head05', '班主任', 2, '班主任'),
  ],
  memos: [
    { id: 1, date: '2026-11-10', subject: '数学', content: '<div>完成课本 P45 练习 1-5</div><div><span style="color:#e74c5e">红字：交卷前检查姓名</span></div><div>预习下一节<span style="background-color:#fff3a0">黄底高亮内容</span></div>', last_edit_time: NOW, last_editor: '电教', attachments: [] },
    { id: 2, date: '2026-11-10', subject: '语文', content: '<div>背诵《离骚》节选</div><div>作文：我的班级（800 字）</div>', last_edit_time: NOW, last_editor: '电教', attachments: [] },
    { id: 3, date: '2026-11-10', subject: '英语', content: '<div>Unit 3 单词表抄写两遍</div>', last_edit_time: NOW, last_editor: '班长', attachments: [] },
  ],
  // 字段名必须与 memo-core/model.rs 的 serde rename 对齐：
  // audit_log 用 created_at/actor（不是 time/by），公告用 createdBy/expiresAt。
  audit_log: [
    { id: 1, created_at: NOW, actor: '电教', action: 'memo-edit', target: '2026-11-10 数学', detail: '编辑作业' },
    { id: 2, created_at: NOW, actor: '电教', action: 'login', target: 'elec01', detail: '登录成功' },
  ],
  sessions: [],
  announcements: [
    { id: 1, title: '运动会报名开始', content: '<div>本周五前各班提交报名表，径赛田赛均可兼报两项。</div>', level: 'important', created_at: NOW, createdBy: '电教', expiresAt: '2026-12-31', attachments: [] },
    { id: 2, title: '期中考试安排', content: '<div>下周一、二期中考试，课表照常，晚自习改为自习答疑。</div>', level: 'urgent', created_at: NOW, createdBy: '班长', expiresAt: '2026-11-30', attachments: [] },
  ],
  finances: [
    { id: 1, date: '2026-11-01', type: 'income', amount: 200, desc: '服务器赞助', by: '电教', createdBy: '电教', created_at: NOW },
    { id: 2, date: '2026-11-05', type: 'expense', amount: 68, desc: '域名续费', by: '电教', createdBy: '电教', created_at: NOW },
  ],
  funds: [
    { id: 1, date: '2026-10-20', type: 'income', amount: 500, desc: '班费收缴（首批）', by: '班长', createdBy: '班长', created_at: NOW, attachments: [] },
    { id: 2, date: '2026-10-28', type: 'expense', amount: 126.5, desc: '运动会饮用水', by: '劳动', createdBy: '劳动', created_at: NOW, attachments: [] },
    { id: 3, date: '2026-11-03', type: 'expense', amount: 45, desc: '打印班会材料', by: '班长', createdBy: '班长', created_at: NOW, attachments: [] },
  ],
  votes: [
    { id: 1, title: '班会课形式投票', options: ['户外游戏', '观影讨论', '自由交流'], anonymous: false, endsAt: '', createdBy: '电教', created_at: NOW, ballots: [{ userId: 2, name: '同学', choice: 0 }, { userId: 3, name: '班长', choice: 1 }, { userId: 4, name: '劳动', choice: 0 }] },
  ],
  wall: [
    { id: 1, author: '同学', anonymous: false, content: '今天食堂的红烧肉不错！', created_at: NOW, device: { os: 'Windows', browser: 'Edge' } },
    { id: 2, author: '匿名', anonymous: true, content: '谁能讲讲数学最后一道题？', created_at: NOW, device: null },
  ],
  messages: [],
  activities: [
    { id: 1, title: '周末爬山', desc: '<div>集合时间地点见群通知，自带水和零食。</div>', date: '2026-11-15', time: '08:00', place: '东门', capacity: 20, gender: 'any', deadline: '2026-11-14', closed: false, joined: [{ userId: 2, name: '同学', note: '' }], createdBy: '电教', created_at: NOW },
  ],
  homeworkDone: [],
  wallReplies: [],
  birthdayWishes: [],
  settings: {
    academicYear: '2026-2027',
    termStart: '2026-09-01',
    termEnd: '2027-01-31',
    holidays: [{ date: '2026-11-07', name: '期中考调休', type: 'off' }],
    countdowns: { enabled: true, items: [{ label: '期中考试', date: '2026-11-17' }, { label: '元旦', date: '2027-01-01' }] },
    duty: {
      odd: { 1: { jobs: [{ t: '教室保洁', w: '同学' }] }, 2: { jobs: [] }, 3: { jobs: [] }, 4: { jobs: [] }, 5: { jobs: [{ t: '倒垃圾', w: '劳动' }] } },
      even: { 1: { jobs: [] }, 2: { jobs: [] }, 3: { jobs: [] }, 4: { jobs: [] }, 5: { jobs: [] } },
    },
    dutyJobs: ['擦黑板', '扫地', '排桌椅', '倒垃圾', '关门窗'],
    weather: { enabled: true, city: '上海' },
    push: { enabled: false, url: '', time: '21:30', format: 'text', method: 'POST' },
    aiChat: { enabled: false, mode: 'openai', models: [] },
    longHomeworks: [
      { id: 1763000000000, subject: '物理', content: '制作水火箭（周五截止）', due: '2026-12-13', createdBy: '电教', createdAt: '2026-11-01 09:00:00' },
    ],
  },
  seq: { users: 5, memos: 3, audit_log: 2, announcements: 2, countdowns: 0, finances: 2, funds: 3, votes: 1, wall: 2, messages: 0, activities: 1, homeworkDone: 0, wallReplies: 0, birthdayWishes: 0 },
};

writeFileSync(join(DIR, 'store.json'), JSON.stringify(store, null, 2), { flag: 'wx', mode: 0o600 });
console.log('SEEDED: ' + join(DIR, 'store.json'));
