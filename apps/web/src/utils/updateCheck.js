// 新版本自动发现：Vite 产物的入口文件名带内容 hash，等价于老版的 ?v= 版本戳。
// 定时拉一次 index.html（no-store），比对入口脚本名；变了就说明服务端发布了新版本。
// 入口名取不到时（多页面/自定义入口名）退化为比对 version.json 的 version 字段，不再静默禁用。
const ENTRY_RE = /index-[A-Za-z0-9_.-]+\.js/
const MINE_VERSION = typeof __APP_VERSION__ !== 'undefined' ? String(__APP_VERSION__) : ''

function entryName(src) {
  const m = String(src || '').match(ENTRY_RE)
  return m ? m[0].replace(/^\//, '') : ''
}

function currentEntry() {
  // 多页面构建里可能有多个入口：取最后一个（主站入口在 float.html 之后时也能取对）
  let last = ''
  for (const s of document.scripts) {
    const name = entryName(s.src)
    if (name) last = name
  }
  return last
}

/** 从 index.html 文本里取最后一个入口脚本名（口径与 currentEntry 一致） */
function entryFromHtml(html) {
  const re = /src="([^"]+)"/g
  let last = ''
  let m
  while ((m = re.exec(String(html || '')))) {
    const name = entryName(m[1])
    if (name) last = name
  }
  return last
}

/**
 * 启动"新版本自动刷新"检查。
 * @param {{ intervalMs?: number, onNewVersion?: () => void }} [options]
 */
export function startUpdateCheck(options = {}) {
  const { intervalMs = 120000, onNewVersion } = options
  const base = import.meta.env.BASE_URL || '/'
  const mine = currentEntry()
  const useVersionFile = !mine && !!MINE_VERSION
  // 既拿不到入口名、也没有注入版本号（纯前端开发态）才放弃
  if ((!mine && !MINE_VERSION) || typeof fetch !== 'function' || typeof AbortController !== 'function') return () => {}

  let stopped = false
  let notified = false
  let timer = 0
  let controller = null
  let checking = false

  function stop() {
    stopped = true
    if (timer) window.clearInterval(timer)
    controller?.abort()
    document.removeEventListener('visibilitychange', onVisible)
  }

  function notifyNew() {
    notified = true
    stop()
    if (onNewVersion) onNewVersion()
  }

  async function check() {
    if (stopped || notified || checking || document.visibilityState === 'hidden') return
    checking = true
    controller = new AbortController()
    const timeout = window.setTimeout(() => controller?.abort(), 10000)
    try {
      /** @type {RequestInit} */
      const fetchOptions = {
        cache: 'no-store',
        credentials: 'same-origin',
        signal: controller.signal,
      }
      if (useVersionFile) {
        // 退化口径：version.json 的 version 与构建注入值比较
        const res = await fetch(base + 'version.json?t=' + Date.now(), fetchOptions)
        if (!res.ok) return
        const data = await res.json()
        const latest = String((data && data.version) || '').replace(/^v/, '')
        if (latest && latest !== MINE_VERSION) notifyNew()
        return
      }
      const res = await fetch(base + 'index.html?t=' + Date.now(), fetchOptions)
      if (!res.ok) return
      const html = await res.text()
      const latest = entryFromHtml(html)
      if (latest && latest !== mine) notifyNew()
    } catch {
      // 断网 / 服务重启：下次再试，不打扰用户
    } finally {
      window.clearTimeout(timeout)
      controller = null
      checking = false
    }
  }

  function onVisible() {
    if (document.visibilityState === 'visible') check()
  }

  timer = window.setInterval(check, intervalMs)
  document.addEventListener('visibilitychange', onVisible)
  check() // 启动立刻查一次
  return stop
}
