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

// 只对 GET 重试：网络层异常（fetch 抛错）与 502/503/504，最多 2 次，延迟 250ms → 500ms。
// 写操作（POST/PUT/PATCH/DELETE）永不重试，避免重复提交。
const RETRY_STATUS = new Set([502, 503, 504])
const RETRY_DELAYS = [250, 500]

function abortError() {
  const err = new Error('请求已取消')
  err.name = 'AbortError'
  return err
}

function sleep(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(abortError())
      return
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort)
      resolve()
    }, ms)
    function onAbort() {
      clearTimeout(timer)
      signal?.removeEventListener('abort', onAbort)
      reject(abortError())
    }
    signal?.addEventListener('abort', onAbort, { once: true })
  })
}

async function fetchWithRetry(url, init) {
  const retryable = String(init.method || 'GET').toUpperCase() === 'GET'
  for (let attempt = 0; ; attempt++) {
    try {
      const res = await fetch(url, init)
      if (retryable && attempt < RETRY_DELAYS.length && RETRY_STATUS.has(res.status)) {
        await sleep(RETRY_DELAYS[attempt], init.signal)
        continue
      }
      return res
    } catch (err) {
      // 主动取消（包括退避等待期间取消）不是网络故障，绝不再发请求。
      const aborted = init.signal?.aborted || err?.name === 'AbortError'
      if (!retryable || aborted || attempt >= RETRY_DELAYS.length) throw err
      await sleep(RETRY_DELAYS[attempt], init.signal)
    }
  }
}

async function request(method, path, body, opts = {}) {
  // noAuthRedirect：401 时不要跳登录页。桌面端悬浮窗这类「常驻小组件」
  // 必须留在原地显示"请先登录"，跳转过去会把整个浮窗变成登录页。
  const { noAuthRedirect, avatarUser, ...fetchOpts } = opts
  // headers 用普通对象存：下面要按 'Content-Type' 逐项写入
  /** @type {RequestInit & { headers: Record<string, string> }} */
  const init = { method, credentials: 'same-origin', headers: {}, ...fetchOpts }
  if (body instanceof FormData) {
    init.body = body // multipart 交给浏览器生成 boundary
  } else if (body !== undefined) {
    init.headers['Content-Type'] = 'application/json'
    init.body = JSON.stringify(body)
  }

  const res = await fetchWithRetry(withBase(path), init)
  const text = await res.text()
  if (init.signal?.aborted) throw abortError()
  let data = null
  if (text) {
    try {
      data = JSON.parse(text)
    } catch {
      if (res.ok) {
        const message = path === '/api/me/avatar' ? '未收到头像保存确认，请刷新后检查' : '服务器响应格式异常，请刷新后重试'
        throw new ApiError(res.status, message)
      }
      data = { error: text.slice(0, 200) }
    }
  }

  // 旧版服务端没有 /api/me/avatar：降级为本地存储，避免头像上传直接报 404。
  if (path === '/api/me/avatar' && res.status === 404 && body instanceof FormData && avatarUser?.username) {
    const file = body.get('file')
    if (!file) throw new ApiError(400, '没有收到图片')
    const avatar = await fileToDataUrl(file)
    await writeLocalAvatar(avatarUser.username, avatar)
    return { ok: true, localOnly: true, user: { ...avatarUser, avatar } }
  }

  if (res.ok && res.status !== 204 && data == null) {
    throw new ApiError(res.status, '服务器响应格式异常，请刷新后重试')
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

  if (path === '/api/me/avatar' && (data?.ok !== true || !data.user?.avatar || data.user.username !== avatarUser?.username)) {
    throw new ApiError(res.status, '未收到头像保存确认，请刷新后检查')
  }
  if ((path === '/api/me' || path === '/api/login') && data?.user?.username && !data.user.avatar) {
    data.user.avatar = await readLocalAvatar(data.user.username)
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
