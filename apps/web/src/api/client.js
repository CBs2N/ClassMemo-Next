// 统一 API 客户端：所有页面只通过这里访问后端，避免 fetch 逻辑散落各处。
// 后端约定：错误一律 JSON { error, needLogin? }；401 + needLogin 表示未登录。
import { readLocalAvatar, writeLocalAvatar, fileToDataUrl } from './compat'

// 部署前缀：挂在子路径（如 /v3/）时接口也要带上前缀，否则全部 404。
// 与 router 的 createWebHistory(BASE_URL) 保持同一口径。
export const BASE = (import.meta.env.BASE_URL || '/').replace(/\/+$/, '')

/** 给站内绝对路径补上部署前缀；外链 / data: / blob: 一律不动。 */
export function withBase(path) {
  if (!path) return path
  if (/^(?:[a-z][a-z0-9+.-]*:|\/\/)/i.test(path)) return path
  return BASE + (path.startsWith('/') ? path : '/' + path)
}

/** 去掉部署前缀：window.location.pathname 带 /v3，vue-router 的 redirect 不带 */
export function stripBase(p) {
  return BASE && p.startsWith(BASE) ? p.slice(BASE.length) || '/' : p
}

export class ApiError extends Error {
  constructor(status, message, needLogin = false) {
    super(message)
    this.status = status
    this.needLogin = needLogin
  }
}

// 最近一次 /api/me 拿到的用户（头像本地降级时复用，避免循环依赖 auth store）
let lastMeUser = null

async function request(method, path, body, opts = {}) {
  // noAuthRedirect：401 时不要跳登录页。桌面端悬浮窗这类「常驻小组件」
  // 必须留在原地显示"请先登录"，跳转过去会把整个浮窗变成登录页。
  const { noAuthRedirect, ...fetchOpts } = opts
  const init = { method, credentials: 'same-origin', headers: {}, ...fetchOpts }
  if (body instanceof FormData) {
    init.body = body // multipart 交给浏览器生成 boundary
  } else if (body !== undefined) {
    init.headers['Content-Type'] = 'application/json'
    init.body = JSON.stringify(body)
  }

  const res = await fetch(withBase(path), init)
  const text = await res.text()
  let data = null
  if (text) {
    try {
      data = JSON.parse(text)
    } catch {
      data = { error: text.slice(0, 200) }
    }
  }

  // 旧版服务端没有 /api/me/avatar：降级为本地存储，避免头像上传直接报 404。
  if (path === '/api/me/avatar' && res.status === 404 && body instanceof FormData) {
    const file = body.get('file')
    const dataUrl = file ? await fileToDataUrl(file) : ''
    writeLocalAvatar(lastMeUser?.username, dataUrl)
    lastMeUser = { ...(lastMeUser || {}), avatar: dataUrl }
    return { ok: true, user: lastMeUser }
  }

  if (!res.ok) {
    const err = new ApiError(res.status, data?.error || `请求失败（${res.status}）`, !!data?.needLogin)
    // 会话过期后不再停留在「看起来已登录」的页面，统一带回跳地址去登录页。
    if (err.needLogin && typeof window !== 'undefined' && !noAuthRedirect) {
      const loginPath = BASE + '/login'
      if (!window.location.pathname.startsWith(loginPath)) {
        // 回跳地址必须是 router 能识别的站内路径：去掉部署前缀（/v3/memo → /memo），
        // 否则 LoginView 里 replace 会拼成 /v3/v3/memo。
        const path = stripBase(window.location.pathname) || '/'
        const back = (path.startsWith('/') ? path : '/' + path) + window.location.search + window.location.hash
        window.location.replace(loginPath + '?redirect=' + encodeURIComponent(back))
      }
    }
    throw err
  }

  // /api/me 是登录态唯一来源；把本地头像合并进去，刷新后仍能显示。
  if (path === '/api/me' && data && typeof data === 'object') {
    if (data.user) {
      lastMeUser = { ...data.user, avatar: data.user.avatar || readLocalAvatar(data.user.username) }
      data.user = lastMeUser
    } else {
      lastMeUser = null
    }
  }
  return data
}

export const api = {
  get: (p, opts) => request('GET', p, undefined, opts),
  post: (p, body, opts) => request('POST', p, body ?? {}, opts),
  put: (p, body, opts) => request('PUT', p, body ?? {}, opts),
  patch: (p, body, opts) => request('PATCH', p, body ?? {}, opts),
  del: (p, opts) => request('DELETE', p, undefined, opts),
  /** 文件上传：fd 里放 file 等字段 */
  upload: (p, fd, opts) => request('POST', p, fd, opts),
}
