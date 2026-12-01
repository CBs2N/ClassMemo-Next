// 悄悄话静态加密（服务端持钥，AES-256-GCM）
// 目标：数据库文件或其备份泄露时，聊天正文不直接可读。
// 密钥来源优先级：DM_ENC_KEY（64 位 hex） > DM_ENC_KEY_FILE > data/.dm-key（首次自动生成，0600）
import crypto from 'crypto';
import fs from 'fs';
import { dirname, resolve } from 'path';
import { config } from '../config.js';

const PREFIX = 'enc:v1:';
const KEY_PATTERN = /^[0-9a-fA-F]{64}$/;

let cachedKey = null;

function loadKey() {
  if (cachedKey) return cachedKey;

  const fromEnv = String(process.env.DM_ENC_KEY || '').trim();
  if (fromEnv) {
    if (!KEY_PATTERN.test(fromEnv)) throw new Error('DM_ENC_KEY 必须是 64 位十六进制字符串');
    cachedKey = Buffer.from(fromEnv, 'hex');
    return cachedKey;
  }

  const keyPath = process.env.DM_ENC_KEY_FILE || resolve(dirname(config.DB_PATH), '.dm-key');
  if (fs.existsSync(keyPath)) {
    const raw = fs.readFileSync(keyPath, 'utf8').trim();
    if (!KEY_PATTERN.test(raw)) throw new Error(`${keyPath} 内容不是 64 位十六进制字符串`);
    cachedKey = Buffer.from(raw, 'hex');
    return cachedKey;
  }

  const generated = crypto.randomBytes(32).toString('hex');
  fs.writeFileSync(keyPath, generated, { mode: 0o600 });
  cachedKey = Buffer.from(generated, 'hex');
  return cachedKey;
}

export function isEncrypted(value) {
  return typeof value === 'string' && value.startsWith(PREFIX);
}

export function encrypt(plain, aad = '') {
  const text = String(plain ?? '');
  if (!text) return text;

  const key = loadKey();
  const iv = crypto.randomBytes(12);
  const cipher = crypto.createCipheriv('aes-256-gcm', key, iv);
  if (aad) cipher.setAAD(Buffer.from(String(aad), 'utf8'));
  const ciphertext = Buffer.concat([cipher.update(text, 'utf8'), cipher.final()]);
  const tag = cipher.getAuthTag();

  return `${PREFIX}${iv.toString('base64')}.${tag.toString('base64')}.${ciphertext.toString('base64')}`;
}

export function decrypt(payload, aad = '') {
  if (!isEncrypted(payload)) return payload;

  try {
    const [ivB64, tagB64, dataB64] = payload.slice(PREFIX.length).split('.');
    if (!ivB64 || !tagB64 || !dataB64) return payload;
    const key = loadKey();
    const decipher = crypto.createDecipheriv('aes-256-gcm', key, Buffer.from(ivB64, 'base64'));
    if (aad) decipher.setAAD(Buffer.from(String(aad), 'utf8'));
    decipher.setAuthTag(Buffer.from(tagB64, 'base64'));
    return Buffer.concat([decipher.update(Buffer.from(dataB64, 'base64')), decipher.final()]).toString('utf8');
  } catch {
    // 密钥不匹配或密文被篡改：不抛错，避免整页 500
    return '[无法解密：密钥不匹配]';
  }
}
