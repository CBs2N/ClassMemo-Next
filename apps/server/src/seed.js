import { initDatabase } from './db/init.js';
import {
  createAnnouncement,
  createCalendarEvent,
  createCountdown,
  createFundRecord,
  createUser,
  getAllUsers,
  getTimetable,
  saveTimetable,
  updateUser,
} from './db/store.js';
import { config } from './config.js';

const username = process.env.SEED_ADMIN_USERNAME || 'admin';
const password = process.env.SEED_ADMIN_PASSWORD || 'ChangeMe123!';

if (process.env.NODE_ENV === 'production' && !process.env.SEED_ADMIN_PASSWORD) {
  throw new Error('生产环境必须通过 SEED_ADMIN_PASSWORD 指定初始管理员密码');
}

await initDatabase();

const users = getAllUsers();
let admin = users.find((user) => user.username === username.toLowerCase());

if (!admin) {
  admin = createUser({
    username,
    password,
    displayName: '系统管理员',
    roleLevel: 3,
    position: '管理员',
    studentId: '000',
  });
  updateUser(admin.id, { first_login: 0 });
  console.log(`已创建管理员：${username} / ${password}`);
} else {
  console.log(`管理员已存在：${username}`);
}

if (process.env.SEED_DEMO_DATA === '1') {
  const student = getAllUsers().find((user) => user.username === 'student');
  if (!student) {
    const created = createUser({
      username: 'student',
      password: 'ChangeMe123!',
      displayName: '示例同学',
      roleLevel: 0,
      position: '学习委员',
      studentId: '001',
    });
    updateUser(created.id, { first_login: 0 });
  }

  if (!getTimetable().length) {
    const periods = [
      ['08:00', '08:45', '语文', 'lesson'],
      ['08:55', '09:40', '数学', 'lesson'],
      ['09:50', '10:35', '英语', 'lesson'],
      ['10:45', '11:30', '物理', 'lesson'],
      ['13:00', '13:45', '化学', 'lesson'],
      ['13:55', '14:40', '生物', 'lesson'],
      ['14:50', '15:35', '历史', 'lesson'],
      ['15:45', '16:30', '体育', 'activity'],
    ];
    saveTimetable(
      [1, 2, 3, 4, 5].flatMap((dayOfWeek) =>
        periods.map(([start, end, name, kind]) => ({ dayOfWeek, start, end, name, kind }))
      )
    );
  }

  createAnnouncement('欢迎使用新版班级门户', '重构版已上线，欢迎体验各模块。', null, 'normal', admin.id);
  createCalendarEvent({
    title: '班级活动',
    start: `${new Date().toISOString().slice(0, 10)}T16:00`,
    end: `${new Date().toISOString().slice(0, 10)}T17:00`,
    allDay: false,
    type: 'activity',
    desc: '示例活动',
    color: '#4f46e5',
  });
  createCountdown('期末考试', `${new Date().getFullYear()}-12-31`, '#ef4444', admin.id);
  createFundRecord(new Date().toISOString().slice(0, 10), 'income', 500, '班级活动经费', admin.id);
  console.log('已写入演示数据');
}

console.log(`数据库：${config.DB_PATH}`);
