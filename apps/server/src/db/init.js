// 数据库初始化 - node:sqlite（Node 内置驱动：零依赖、WAL、外键、写即持久化）
import fs from 'fs';
import { dirname } from 'path';
import { DatabaseSync } from 'node:sqlite';
import { config } from '../config.js';

let db = null;

const SCHEMA = `
    CREATE TABLE IF NOT EXISTS users (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      username TEXT UNIQUE NOT NULL,
      password_hash TEXT NOT NULL,
      display_name TEXT NOT NULL,
      role_level INTEGER DEFAULT 0,
      position TEXT,
      position2 TEXT,
      gender TEXT DEFAULT '',
      signature TEXT DEFAULT '',
      birthday TEXT DEFAULT '',
      avatar TEXT DEFAULT '',
      online INTEGER DEFAULT 0,
      last_seen_at TEXT,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      first_login INTEGER DEFAULT 1,
      show_signature INTEGER DEFAULT 1,
      show_birthday INTEGER DEFAULT 0,
      anon_code TEXT DEFAULT '',
      student_id TEXT DEFAULT ''
    );

    CREATE TABLE IF NOT EXISTS timetable (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      day_of_week INTEGER NOT NULL,
      start_time TEXT NOT NULL,
      end_time TEXT NOT NULL,
      name TEXT NOT NULL,
      kind TEXT NOT NULL
    );

    CREATE TABLE IF NOT EXISTS swaps (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      entry_a_id INTEGER NOT NULL,
      entry_b_id INTEGER NOT NULL,
      mode TEXT NOT NULL,
      week_start TEXT,
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (entry_a_id) REFERENCES timetable(id),
      FOREIGN KEY (entry_b_id) REFERENCES timetable(id),
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS holidays (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL UNIQUE,
      name TEXT NOT NULL,
      is_workday INTEGER DEFAULT 0
    );

    CREATE TABLE IF NOT EXISTS memos (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL,
      subject TEXT NOT NULL,
      content TEXT NOT NULL,
      html_legacy TEXT,
      attachments TEXT DEFAULT '[]',
      updated_at TEXT DEFAULT (datetime('now', 'localtime')),
      version INTEGER DEFAULT 1,
      UNIQUE(date, subject)
    );

    CREATE TABLE IF NOT EXISTS homework_done (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL,
      subject TEXT NOT NULL,
      done INTEGER DEFAULT 0,
      items TEXT DEFAULT '[]',
      UNIQUE(date, subject)
    );

    CREATE TABLE IF NOT EXISTS long_homeworks (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      subject TEXT NOT NULL,
      content TEXT NOT NULL,
      due TEXT NOT NULL,
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS long_homework_done (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      long_id INTEGER NOT NULL,
      user_id INTEGER NOT NULL,
      done INTEGER DEFAULT 0,
      UNIQUE(long_id, user_id),
      FOREIGN KEY (long_id) REFERENCES long_homeworks(id),
      FOREIGN KEY (user_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS memo_history (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL,
      subject TEXT NOT NULL,
      content TEXT NOT NULL,
      updated_at TEXT DEFAULT (datetime('now', 'localtime'))
    );

    CREATE TABLE IF NOT EXISTS attachments (
      id TEXT PRIMARY KEY,
      date TEXT NOT NULL,
      subject TEXT NOT NULL,
      name TEXT NOT NULL,
      type TEXT NOT NULL,
      size INTEGER NOT NULL,
      url TEXT NOT NULL,
      uploaded_at TEXT DEFAULT (datetime('now', 'localtime')),
      expires_at TEXT
    );

    CREATE TABLE IF NOT EXISTS override_settings (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL UNIQUE,
      days INTEGER NOT NULL
    );

    CREATE TABLE IF NOT EXISTS message_threads (
      id TEXT PRIMARY KEY,
      thread_key TEXT,
      participant_ids TEXT NOT NULL,
      anonymous INTEGER DEFAULT 0,
      last_message TEXT,
      last_message_at TEXT,
      created_at TEXT DEFAULT (datetime('now', 'localtime'))
    );

    CREATE TABLE IF NOT EXISTS messages (
      id TEXT PRIMARY KEY,
      thread_id TEXT NOT NULL,
      sender_id INTEGER NOT NULL,
      sender_name TEXT NOT NULL,
      text TEXT NOT NULL,
      anonymous INTEGER DEFAULT 0,
      links TEXT DEFAULT '[]',
      read INTEGER DEFAULT 0,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      device TEXT,
      FOREIGN KEY (thread_id) REFERENCES message_threads(id),
      FOREIGN KEY (sender_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS wall_posts (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      author_id INTEGER NOT NULL,
      author_name TEXT NOT NULL,
      content TEXT NOT NULL,
      anonymous INTEGER DEFAULT 0,
      links TEXT DEFAULT '[]',
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      device TEXT,
      FOREIGN KEY (author_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS wall_replies (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      post_id INTEGER NOT NULL,
      author_id INTEGER NOT NULL,
      author_name TEXT NOT NULL,
      content TEXT NOT NULL,
      anonymous INTEGER DEFAULT 0,
      links TEXT DEFAULT '[]',
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      device TEXT,
      FOREIGN KEY (post_id) REFERENCES wall_posts(id),
      FOREIGN KEY (author_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS announcements (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      title TEXT NOT NULL,
      content TEXT NOT NULL,
      level TEXT DEFAULT 'normal',
      expires_at TEXT,
      attachments TEXT DEFAULT '[]',
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS birthday_wishes (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      user_id INTEGER NOT NULL,
      text TEXT NOT NULL,
      anonymous INTEGER DEFAULT 0,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (user_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS duty_entries (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL,
      user_id INTEGER NOT NULL,
      user_name TEXT NOT NULL,
      position TEXT,
      UNIQUE(date),
      FOREIGN KEY (user_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS fund_records (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL,
      type TEXT NOT NULL,
      amount REAL NOT NULL,
      desc TEXT NOT NULL,
      attachments TEXT DEFAULT '[]',
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS finance_records (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      date TEXT NOT NULL,
      type TEXT NOT NULL,
      amount REAL NOT NULL,
      desc TEXT NOT NULL,
      attachments TEXT DEFAULT '[]',
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS votes (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      title TEXT NOT NULL,
      options TEXT NOT NULL,
      type TEXT NOT NULL,
      anonymous INTEGER DEFAULT 0,
      deadline TEXT NOT NULL,
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      closed INTEGER DEFAULT 0,
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS vote_records (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      vote_id INTEGER NOT NULL,
      user_id INTEGER NOT NULL,
      option_ids TEXT NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (vote_id) REFERENCES votes(id),
      FOREIGN KEY (user_id) REFERENCES users(id),
      UNIQUE(vote_id, user_id)
    );

    CREATE TABLE IF NOT EXISTS activities (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      title TEXT NOT NULL,
      desc TEXT NOT NULL,
      limit_count INTEGER,
      deadline TEXT NOT NULL,
      hot INTEGER DEFAULT 0,
      participants TEXT DEFAULT '[]',
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      closed INTEGER DEFAULT 0,
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS calendar_events (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      title TEXT NOT NULL,
      start_time TEXT NOT NULL,
      end_time TEXT NOT NULL,
      all_day INTEGER DEFAULT 0,
      type TEXT NOT NULL,
      desc TEXT,
      color TEXT
    );

    CREATE TABLE IF NOT EXISTS countdowns (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      title TEXT NOT NULL,
      target_date TEXT NOT NULL,
      color TEXT,
      created_by INTEGER NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (created_by) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS weather_cache (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      city TEXT NOT NULL,
      payload TEXT NOT NULL,
      updated_at TEXT DEFAULT (datetime('now', 'localtime')),
      UNIQUE(city)
    );

    CREATE TABLE IF NOT EXISTS ai_chats (
      id TEXT PRIMARY KEY,
      user_id INTEGER NOT NULL,
      messages TEXT NOT NULL,
      updated_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (user_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS admin_logs (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      user_id INTEGER NOT NULL,
      user_name TEXT NOT NULL,
      module TEXT NOT NULL,
      action TEXT NOT NULL,
      detail TEXT,
      ip TEXT,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      FOREIGN KEY (user_id) REFERENCES users(id)
    );

    CREATE TABLE IF NOT EXISTS settings (
      key TEXT PRIMARY KEY,
      value TEXT NOT NULL,
      updated_at TEXT DEFAULT (datetime('now', 'localtime'))
    );

    CREATE TABLE IF NOT EXISTS refresh_tokens (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      user_id INTEGER NOT NULL,
      token_hash TEXT NOT NULL UNIQUE,
      expires_at TEXT NOT NULL,
      created_at TEXT DEFAULT (datetime('now', 'localtime')),
      revoked INTEGER DEFAULT 0,
      FOREIGN KEY (user_id) REFERENCES users(id)
    );

    CREATE INDEX IF NOT EXISTS idx_memos_date ON memos(date);
    CREATE INDEX IF NOT EXISTS idx_homework_done_date ON homework_done(date);
    CREATE INDEX IF NOT EXISTS idx_messages_thread ON messages(thread_id);
    CREATE INDEX IF NOT EXISTS idx_wall_posts_created ON wall_posts(created_at);
    CREATE INDEX IF NOT EXISTS idx_refresh_tokens_user ON refresh_tokens(user_id);
    CREATE INDEX IF NOT EXISTS idx_refresh_tokens_hash ON refresh_tokens(token_hash);
  `;

const DEFAULT_SETTINGS = [
  { key: 'version', value: config.VERSION },
  { key: 'positionLimits', value: '{}' },
  { key: 'weather', value: JSON.stringify(config.WEATHER_DEFAULT) },
  { key: 'clientDownload', value: '{}' },
  { key: 'push', value: JSON.stringify({ vapidPublicKey: '', vapidPrivateKey: '', enabled: false }) },
  { key: 'term', value: JSON.stringify({ academicYear: '', termStart: '', termEnd: '' }) },
];

function migrate(conn) {
  // 旧库补列（CREATE TABLE IF NOT EXISTS 不会修改已存在的表）
  const columns = conn.prepare('PRAGMA table_info(message_threads)').all().map((row) => row.name);
  if (columns.length && !columns.includes('thread_key')) {
    conn.exec('ALTER TABLE message_threads ADD COLUMN thread_key TEXT;');
  }

  try {
    conn.exec(`
      UPDATE message_threads
      SET thread_key = (
        SELECT group_concat(value, '-')
        FROM (
          SELECT value FROM json_each(message_threads.participant_ids) ORDER BY CAST(value AS INTEGER)
        )
      )
      WHERE thread_key IS NULL
    `);
  } catch (error) {
    console.warn('thread_key 回填跳过：', error.message);
  }

  conn.exec('CREATE INDEX IF NOT EXISTS idx_thread_key ON message_threads(thread_key);');
}

function seedSettings(conn) {
  const stmt = conn.prepare('INSERT OR IGNORE INTO settings (key, value) VALUES (?, ?)');
  for (const item of DEFAULT_SETTINGS) stmt.run(item.key, item.value);
}

export function initDatabase() {
  if (db) return db;

  fs.mkdirSync(dirname(config.DB_PATH), { recursive: true });
  db = new DatabaseSync(config.DB_PATH);

  db.exec('PRAGMA journal_mode = WAL');
  db.exec('PRAGMA foreign_keys = ON');
  db.exec('PRAGMA busy_timeout = 5000');
  db.exec('PRAGMA synchronous = NORMAL');

  db.exec(SCHEMA);
  migrate(db);
  seedSettings(db);

  console.log(`✅ 数据库初始化完成 (node:sqlite, WAL) — ${config.DB_PATH}`);
  return db;
}

export function getDB() {
  if (!db) throw new Error('数据库未初始化');
  return db;
}

/** 备份前调用：把 WAL 内容合并回主库文件，保证单文件可拷贝 */
export function checkpoint() {
  if (db) db.exec('PRAGMA wal_checkpoint(TRUNCATE)');
}

/** 一致性快照（不停写），失败时降级为 checkpoint + 文件复制 */
export function backupTo(targetPath) {
  const conn = getDB();
  const escaped = String(targetPath).replace(/'/g, "''");
  try {
    conn.exec(`VACUUM INTO '${escaped}'`);
  } catch {
    conn.exec('PRAGMA wal_checkpoint(TRUNCATE)');
    fs.copyFileSync(config.DB_PATH, targetPath);
  }
}

export function closeDatabase() {
  if (!db) return;
  db.exec('PRAGMA wal_checkpoint(TRUNCATE)');
  db.close();
  db = null;
}
