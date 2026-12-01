// JWT 认证工具
import jwt from 'jsonwebtoken';
import crypto from 'crypto';
import { config } from '../config.js';
import { verifyRefreshToken, storeRefreshToken, revokeRefreshToken, revokeAllUserRefreshTokens, cleanExpiredRefreshTokens } from '../db/store.js';

const { JWT_SECRET, JWT_REFRESH_SECRET, ACCESS_TOKEN_EXPIRY, REFRESH_TOKEN_EXPIRY, REFRESH_TOKEN_EXPIRY_SHORT } = config;

// 生成 Access Token
export function generateAccessToken(user) {
  return jwt.sign(
    {
      userId: user.id,
      username: user.username,
      roleLevel: user.role_level,
    },
    JWT_SECRET,
    { expiresIn: ACCESS_TOKEN_EXPIRY }
  );
}

// 生成 Refresh Token
export async function generateRefreshToken(user, remember = false) {
  const token = jwt.sign(
    // jti 保证同一秒内多次签发也不会产生完全相同的 token（refresh_tokens.token_hash 有 UNIQUE 约束）
    { userId: user.id, type: 'refresh', jti: crypto.randomUUID() },
    JWT_REFRESH_SECRET,
    { expiresIn: remember ? REFRESH_TOKEN_EXPIRY : REFRESH_TOKEN_EXPIRY_SHORT }
  );

  // 计算过期时间
  const decoded = jwt.decode(token);
  await storeRefreshToken(user.id, token, new Date(decoded.exp * 1000).toLocaleString('zh-CN', { hour12: false }));

  return token;
}

// 验证 Access Token
export function verifyAccessToken(token) {
  try {
    return jwt.verify(token, JWT_SECRET);
  } catch {
    return null;
  }
}

// 验证 Refresh Token 并返回新的 Access Token
export async function refreshAccessToken(refreshToken) {
  // 先清理过期 token
  await cleanExpiredRefreshTokens();

  const user = await verifyRefreshToken(refreshToken);
  if (!user) return null;

  // 撤销旧的 refresh token
  await revokeRefreshToken(refreshToken);

  // 生成新的 token 对
  const newAccessToken = generateAccessToken(user);
  const newRefreshToken = await generateRefreshToken(user, true); // 刷新时默认长期

  return {
    token: newAccessToken,
    refreshToken: newRefreshToken,
    // verifyRefreshToken 返回的是数据库行（snake_case），这里显式映射一次
    user: {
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
    },
  };
}

// 登出 - 撤销 refresh token
export async function logout(refreshToken) {
  if (refreshToken) {
    await revokeRefreshToken(refreshToken);
  }
}

// 从请求中提取 token
export function extractToken(req) {
  // 优先从 Authorization header 获取
  const authHeader = req.headers.authorization;
  if (authHeader && authHeader.startsWith('Bearer ')) {
    return authHeader.slice(7);
  }
  // 兼容 cookie
  if (req.cookies && req.cookies.access_token) {
    return req.cookies.access_token;
  }
  return null;
}

// 认证中间件
export function authMiddleware(req, res, next) {
  const token = extractToken(req);
  if (!token) {
    return res.status(401).json({ error: '未提供认证令牌', code: 'UNAUTHORIZED' });
  }

  const decoded = verifyAccessToken(token);
  if (!decoded) {
    return res.status(401).json({ error: '认证令牌无效或已过期', code: 'TOKEN_INVALID' });
  }

  req.user = decoded;
  next();
}

// 可选认证中间件（不强制要求登录）
export function optionalAuthMiddleware(req, res, next) {
  const token = extractToken(req);
  if (token) {
    const decoded = verifyAccessToken(token);
    if (decoded) {
      req.user = decoded;
    }
  }
  next();
}

// 权限检查中间件
export function requireRole(minRoleLevel) {
  return (req, res, next) => {
    const checkRole = () => {
      if (req.user.roleLevel < minRoleLevel) {
        return res.status(403).json({ error: '权限不足', code: 'FORBIDDEN' });
      }
      next();
    };

    if (!req.user) return authMiddleware(req, res, checkRole);
    checkRole();
  };
}

// 管理员中间件
export const requireAdmin = requireRole(2);

// 超管中间件
export const requireSuperAdmin = requireRole(3);