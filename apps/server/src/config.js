// 班级门户后端配置 - 支持环境变量覆盖，便于服务器部署
import { fileURLToPath } from 'url';
import { dirname, resolve } from 'path';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'fs';
import { randomBytes } from 'crypto';

const __filename = fileURLToPath(import.meta.url);
const __dirname = dirname(__filename);

let cachedVersion = null;
function getVersion() {
  if (cachedVersion) return cachedVersion;
  try {
    const rootPkgPath = resolve(__dirname, '../../../package.json');
    const rootPkg = JSON.parse(readFileSync(rootPkgPath, 'utf-8'));
    cachedVersion = rootPkg.version || '2.0.0';
  } catch {
    cachedVersion = process.env.APP_VERSION || '2.0.0';
  }
  return cachedVersion;
}

const DB_PATH = process.env.DB_PATH || resolve(__dirname, '../data/memo.db');
const DATA_DIR = dirname(DB_PATH);
mkdirSync(DATA_DIR, { recursive: true });

function loadSecret(environmentKey, fileName) {
  const fromEnvironment = process.env[environmentKey];
  if (fromEnvironment) return fromEnvironment;
  const secretPath = resolve(DATA_DIR, fileName);
  if (existsSync(secretPath)) return readFileSync(secretPath, 'utf-8').trim();
  const generated = randomBytes(48).toString('hex');
  writeFileSync(secretPath, generated, { mode: 0o600 });
  return generated;
}

const configuredOrigins = (process.env.CORS_ORIGIN || 'http://localhost:5173,http://localhost:4173')
  .split(',')
  .map((origin) => origin.trim())
  .filter(Boolean);

export const config = {
  PORT: Number.parseInt(process.env.PORT, 10) || 3000,

  JWT_SECRET: loadSecret('JWT_SECRET', '.jwt-secret'),
  JWT_REFRESH_SECRET: loadSecret('JWT_REFRESH_SECRET', '.jwt-refresh-secret'),

  ACCESS_TOKEN_EXPIRY: '15m',
  REFRESH_TOKEN_EXPIRY: '7d',
  REFRESH_TOKEN_EXPIRY_SHORT: '1d',

  DB_PATH,

  get VERSION() {
    return getVersion();
  },

  DAILY_RESET_HOUR: 8,
  SESSION_DAYS: 30,

  UPLOAD_DIR: process.env.UPLOAD_DIR || resolve(DATA_DIR, 'uploads'),
  MAX_FILE_SIZE: 100 * 1024 * 1024,

  CORS_ORIGINS: [
    ...new Set([
      ...configuredOrigins,
      'tauri://localhost',
      'http://tauri.localhost',
      'https://tauri.localhost',
    ]),
  ],

  WEATHER_DEFAULT: {
    city: '上海',
    lat: 31.2205,
    lon: 121.4245,
    enabled: true,
  },

  LOGIN_FAIL_WINDOW: 10 * 60 * 1000,
  LOGIN_LOCK_MS: 10 * 60 * 1000,
  LOGIN_MAX_PER_ACCOUNT: 5,
};
