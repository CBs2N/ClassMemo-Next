// 离线能力：静态资源 cache-first，页面 HTML network-first（断网回退缓存）。
// /api/ 与 /downloads/ 一律走网络、不缓存：接口数据与下载包不能离线陈旧。
// 改缓存策略或要强制刷新离线内容时，把 VERSION 往上加一位即可。
// 版本号：构建期由 vite.config.js 注入 version.json 里的真实版本号
//（public/ 下的文件是原样拷贝的，define 不作用到它，只能在构建产物上做替换）。
// 换版本 = 换缓存名，activate 时 dropOldCaches 会把上一版带 hash 的静态资源缓存清掉，
// 不会像写死 'v1' 那样越攒越多。
const VERSION = '__APP_VERSION__'
const CACHE_PREFIX = 'classmemo-'
const STATIC_CACHE = `${CACHE_PREFIX}static-${VERSION}`
const HTML_CACHE = `${CACHE_PREFIX}html-${VERSION}`
const KEEP = new Set([STATIC_CACHE, HTML_CACHE])
const APP_SHELL = new URL('./', self.registration.scope).href
const APP_INDEX = new URL('index.html', self.registration.scope).href
const FLOAT_PATH = new URL('float.html', self.registration.scope).pathname

// /assets/* 是构建产物（带 hash），字体与图标按扩展名识别。
const STATIC_EXT = /\.(?:js|mjs|css|woff2?|ttf|otf|eot|svg|png|jpe?g|gif|webp|avif|ico)$/i
const NEVER_CACHE = /(^|\/)(?:api|downloads)(?:\/|$)/

const cacheable = (res) => res.ok && res.type === 'basic'

async function dropOldCaches() {
  const keys = await caches.keys()
  // 同源可能部署其他应用，只能清理本应用自己的旧缓存。
  const oldKeys = keys.filter((key) => key.startsWith(CACHE_PREFIX) && !KEEP.has(key))
  await Promise.all(oldKeys.map((key) => caches.delete(key)))
}

self.addEventListener('install', (event) => {
  event.waitUntil(self.skipWaiting())
})

self.addEventListener('activate', (event) => {
  event.waitUntil(dropOldCaches().catch(() => {}).then(() => self.clients.claim()))
})

// 隐私模式可能连打开、读取缓存都不允许；不能连正常网络请求也一起阻断。
async function openCache(name) {
  try {
    return await caches.open(name)
  } catch {
    return null
  }
}

async function matchCache(cache, key) {
  if (!cache) return null
  try {
    return await cache.match(key)
  } catch {
    return null
  }
}

async function putCache(cache, req, res) {
  if (!cache || !cacheable(res)) return
  try {
    await cache.put(req, res.clone())
  } catch {
    // 配额不足或隐私模式拒绝写入时，仍正常返回网络响应。
  }
}

async function cacheFirst(req) {
  const cache = await openCache(STATIC_CACHE)
  const cached = await matchCache(cache, req)
  if (cached) return cached
  const res = await fetch(req)
  await putCache(cache, req, res)
  return res
}

async function networkFirst(req) {
  const cache = await openCache(HTML_CACHE)
  try {
    const res = await fetch(req)
    await putCache(cache, req, res)
    return res
  } catch (err) {
    // SPA 所有路由都回 index.html：精确命中不了就退回缓存里的应用外壳。
    const cached = await matchCache(cache, req)
    if (cached) return cached
    // 悬浮窗是独立入口，不能在小窗里打开整个主站。
    if (new URL(req.url).pathname === FLOAT_PATH) throw err
    const shell = (await matchCache(cache, APP_SHELL)) || (await matchCache(cache, APP_INDEX))
    if (shell) return shell
    throw err
  }
}

function respondAndKeepAlive(event, response) {
  event.respondWith(response)
  // response 内部的 cache.put 已 await；waitUntil 覆盖整个写入过程，不留下悬空 Promise。
  event.waitUntil(response.then(() => undefined, () => undefined))
}

self.addEventListener('fetch', (event) => {
  const req = event.request
  if (req.method !== 'GET') return
  const url = new URL(req.url)
  if (url.origin !== self.location.origin) return
  if (NEVER_CACHE.test(url.pathname) || /\/qr\//.test(url.pathname)) return
  if (req.mode === 'navigate' || req.destination === 'document') {
    respondAndKeepAlive(event, networkFirst(req))
    return
  }
  if (/\/assets\//.test(url.pathname) || STATIC_EXT.test(url.pathname)) {
    respondAndKeepAlive(event, cacheFirst(req))
  }
})
