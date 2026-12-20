<script setup>
import { computed, ref, watch, onMounted, onBeforeUnmount } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import AppLayout from './layouts/AppLayout.vue'
import ToastHost from './components/ToastHost.vue'
import { useAuthStore } from './stores/auth'
import { useUiStore } from './stores/ui'
import { useUnreadStore } from './stores/unread'
import { connectWs, disconnectWs, onWs } from './ws'
import { invalidateMemoCache } from './views/home/homeData'
import { api } from './api/client'
import { isTauri, invokeResult, invokeSafe } from './api/tauri'

const route = useRoute()
const router = useRouter()
const auth = useAuthStore()
const ui = useUiStore()
const unread = useUnreadStore()

// 收到新悄悄话定向推送（契约字段 fromName）：红点立即刷新 + 顶部提示（与旧版一致）
const offDm = onWs('dm', (msg) => {
  unread.refresh()
  if (msg.fromName) ui.toast(`💬 ${msg.fromName} 给你发了悄悄话`)
})

// 作业/长作业更新：**全站**收，页面在哪都把首页缓存丢掉。
// 以前只有首页自己订阅，用户在备忘录页改完作业再回首页，
// 首页拿到的是模块级缓存里的旧数据 —— 只能手动刷新才看得到新作业。
const offMemo = onWs('memo-update', (msg) => {
  invalidateMemoCache()
  // 自己改的不提示（页面已经在刷新了）
  if (msg && msg.by && auth.user && msg.by === auth.user.username) return
  ui.toast('📚 作业已更新，回到首页即可看到')
})
const offLong = onWs('longhw', () => {
  invalidateMemoCache()
})

// meta.public 的页面（登录页）不带侧边栏布局
const bare = computed(() => !!route.meta.public)

// 液态玻璃视差：只在玻璃主题且未开启减少透明度时写入滚动位置，
// 避免普通主题和低性能偏好下仍触发全屏背景重绘。
let scrollRaf = 0
const reducedTransparency = window.matchMedia('(prefers-reduced-transparency: reduce)')
function onScroll() {
  if (scrollRaf || document.documentElement.dataset.theme !== 'glass' || reducedTransparency.matches) return
  scrollRaf = requestAnimationFrame(() => {
    scrollRaf = 0
    document.documentElement.style.setProperty('--scroll-p', String(window.scrollY))
  })
}

// 低性能设备自动降级：连续 2 秒实测 <30fps 就关掉玻璃模糊/视差。
// 只在页面前台采样，最多 6 秒，采样完即停，不常驻占用主线程。
const PERF_KEY = 'classmemo.perf.low'
let perfRaf = 0
let perfFrames = 0
let perfStart = 0
let perfLowStreak = 0
let perfSeconds = 0
function applyLowPerf() {
  document.documentElement.dataset.perf = 'low'
  try { localStorage.setItem(PERF_KEY, '1') } catch { /* 隐私模式忽略 */ }
}
function samplePerf(now) {
  if (document.visibilityState !== 'visible') {
    perfStart = 0
    perfFrames = 0
    perfRaf = requestAnimationFrame(samplePerf)
    return
  }
  if (!perfStart) perfStart = now
  perfFrames += 1
  const span = now - perfStart
  if (span >= 1000) {
    const fps = (perfFrames * 1000) / span
    perfLowStreak = fps < 30 ? perfLowStreak + 1 : 0
    perfFrames = 0
    perfStart = now
    perfSeconds += 1
    if (perfLowStreak >= 2 || perfSeconds >= 6) {
      perfRaf = 0
      if (perfLowStreak >= 2) applyLowPerf()
      return
    }
  }
  perfRaf = requestAnimationFrame(samplePerf)
}
function startPerfProbe() {
  try {
    if (localStorage.getItem(PERF_KEY) === '1') { applyLowPerf(); return }
  } catch { /* 隐私模式忽略 */ }
  // Android WebView（尤其国产 ROM 的旧内核）合成能力弱，默认直接降级：
  // 液态玻璃的 backdrop-filter 与全屏渐变视差在弱 GPU 上会拖垮滚动。
  if (/Android/i.test(navigator.userAgent)) { applyLowPerf(); return }
  if (perfRaf) return
  perfRaf = requestAnimationFrame(samplePerf)
}

// 班级标题：后台可改，存在 settings.classTitle，改完刷新即生效。
async function loadClassTitle() {
  try {
    const meta = await api.get('/api/meta')
    ui.classTitle = (meta?.classTitle || '').trim()
  } catch { /* 取不到就用默认文案 */ }
}

// ---- 桌面端（客户端程序）自动更新 ----
// 桌面端主窗口就是网页，所以新版提示要在这里弹；点下载页的安装包链接时，
// 改成「下载到下载文件夹 → 呼出安装器 → 退出本程序」，而不是浏览器直接下载。
const clientUpdate = ref(null)
const updating = ref(false)

async function checkDesktopUpdate() {
  if (!isTauri()) return
  const result = await invokeResult('check_client_update', { force: false })
  if (!result.ok) {
    // 更新命令被 ACL/网络拒绝时给出真实原因，不再静默失败。
    console.warn('[client-update]', result.error)
    return
  }
  const st = result.value
  if (st && st.hasUpdate) {
    clientUpdate.value = st
    ui.toast(`发现新版本 ${st.latest}`, 'info')
  }
}

async function installDesktopUpdate(url) {
  if (updating.value) return
  updating.value = true
  ui.toast('正在下载新版本，请稍候…', 'info')
  const installed = await invokeResult('client_download_and_install', { url: url || null })
  if (installed.ok && installed.value) {
    updating.value = false
    ui.toast('新版本已下载，正在启动安装程序…', 'ok')
    return
  }
  // 自动安装失败（被安全软件拦截 / 安装器起不来）时不要只报错：
  // 至少把 exe 下到「下载」文件夹并打开目录，用户双击就能装。
  const downloaded = await invokeResult('client_download_only', { url: url || null })
  updating.value = false
  if (downloaded.ok && downloaded.value) {
    await invokeSafe('client_open_downloads')
    ui.toast('安装器未能自动启动，安装包已下载到「下载」文件夹，请双击安装', 'info')
  } else {
    const reason = (!downloaded.ok && downloaded.error) || (!installed.ok && installed.error) || '未知错误'
    ui.toast(`下载失败：${reason}`, 'err')
  }
}

function onDocClick(event) {
  if (!isTauri()) return
  const link = event.target?.closest?.('a[href]')
  if (!link) return
  const href = link.getAttribute('href') || ''
  if (!/\.exe(\?|#|$)/i.test(href)) return
  event.preventDefault()
  event.stopPropagation()
  void installDesktopUpdate(href)
}

// 切换账号时让旧请求失效，并使用新会话重新订阅。
watch(
  () => auth.user?.username,
  (username) => {
    unread.clear()
    disconnectWs()
    if (username) connectWs()
  },
)
// 未捕获错误兜底：原生错误文案（如 "X is not a function"）看不出出处，
// 这里把消息 + 出错的脚本文件一起显示出来，线上排查一眼定位。
function logError(kind, message, source) {
  const where = source ? ` @ ${String(source).split('/').pop()}` : ''
  console.error(`[${kind}] ${message}${where}`, source || '')
  try {
    const list = JSON.parse(localStorage.getItem('classmemo.errors') || '[]')
    list.unshift({ kind, message: String(message).slice(0, 200), where: where.slice(0, 80), at: Date.now() })
    localStorage.setItem('classmemo.errors', JSON.stringify(list.slice(0, 20)))
  } catch { /* 隐私模式忽略 */ }
  return where
}

let lastErrorToast = { key: '', at: 0 }
function reportError(kind, message, source) {
  const where = logError(kind, message, source)
  const key = `${kind}:${message}:${where}`
  const now = Date.now()
  // 同一个错误短时间内重复触发（旧内核常见）只弹一次，避免刷屏
  if (lastErrorToast.key === key && now - lastErrorToast.at < 4000) return
  lastErrorToast = { key, at: now }
  ui.toast(`${kind}: ${String(message).slice(0, 60)}${where}`, 'err')
}

// 旧 WebKit 会把跨源脚本（浏览器/手表客户端自己注入的脚本）抛出的异常
// 统一抹成没有来源的 "Script error."，与站点代码无关：只记录不弹 toast，
// 否则每次打开页面都会弹一个吓人的「页面异常」，用户以为站点坏了。
function isOpaqueScriptError(message, source, error) {
  if (error || source) return false
  return /^script error\.?$/i.test(String(message || '').trim())
}

function isCrossOriginSource(source) {
  if (!source) return false
  try {
    return new URL(source, location.href).origin !== location.origin
  } catch {
    return false
  }
}

function onWindowError(event) {
  const message = event.message || '未知错误'
  const source = event.filename || ''
  if (isOpaqueScriptError(message, source, event.error) || isCrossOriginSource(source)) {
    logError('外部脚本异常', message, source)
    return
  }
  reportError('页面异常', message, source)
}

function onWindowRejection(event) {
  const reason = event.reason
  reportError('未处理的 Promise', (reason && reason.message) || String(reason), '')
}

// 路由懒加载失败（旧内核缺 API / 断网 / 发版后旧 chunk 失效）时给出可见提示与重试入口，
// 不让用户对着空白内容区猜；错误同时进 classmemo.errors 便于线上排查。
const routeError = ref('')
const offRouteError = router.onError((err) => {
  const msg = (err && err.message) || String(err || '未知错误')
  routeError.value = msg
  reportError('页面加载失败', msg, '')
})
const offRouteDone = router.afterEach(() => {
  routeError.value = ''
})
function reloadPage() {
  window.location.reload()
}

onMounted(() => {
  window.addEventListener('error', onWindowError)
  window.addEventListener('unhandledrejection', onWindowRejection)
  ui.applyTheme()
  if (auth.isLogin) connectWs()
  window.addEventListener('scroll', onScroll, { passive: true })
  reducedTransparency.addEventListener('change', onScroll)
  onScroll()
  startPerfProbe()
  void loadClassTitle()
  document.addEventListener('click', onDocClick, true)
  void checkDesktopUpdate()
})
onBeforeUnmount(() => {
  document.removeEventListener('click', onDocClick, true)
  window.removeEventListener('error', onWindowError)
  window.removeEventListener('unhandledrejection', onWindowRejection)
  window.removeEventListener('scroll', onScroll)
  reducedTransparency.removeEventListener('change', onScroll)
  if (scrollRaf) cancelAnimationFrame(scrollRaf)
  if (perfRaf) cancelAnimationFrame(perfRaf)
  disconnectWs()
  unread.clear()
  if (offDm) offDm()
  if (offMemo) offMemo()
  if (offLong) offLong()
  if (offRouteError) offRouteError()
  if (offRouteDone) offRouteDone()
})
</script>

<template>
  <router-view v-if="bare" />
  <AppLayout v-else-if="auth.isLogin && !auth.user.firstLogin && route.matched.length" :key="auth.user.username" />
  <!-- 桌面端发现新版：常驻提示条，toast 一闪而过太容易被漏掉 -->
  <div v-if="clientUpdate?.hasUpdate" class="update-bar">
    <span>发现新版本 {{ clientUpdate.latest }}</span>
    <button class="btn primary sm" :disabled="updating" @click="installDesktopUpdate()">
      {{ updating ? '下载中…' : '立即下载并安装' }}
    </button>
    <button class="btn ghost sm" @click="clientUpdate = null">稍后</button>
  </div>
  <div v-if="routeError" class="route-error" role="alert">
    <strong>页面加载失败</strong>
    <span class="route-error-msg">{{ routeError }}</span>
    <button class="btn primary sm" type="button" @click="reloadPage">重新加载</button>
  </div>
  <ToastHost />
</template>

<style scoped>
.update-bar {
  position: fixed;
  left: 50%;
  bottom: 18px;
  transform: translateX(-50%);
  z-index: 320;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 14px;
  border-radius: 999px;
  background: var(--panel-solid);
  border: 1px solid var(--line);
  box-shadow: var(--shadow-lg);
  font-size: 13px;
}

.route-error {
  position: fixed;
  right: 8px;
  bottom: calc(60px + env(safe-area-inset-bottom, 0px));
  left: 8px;
  z-index: 400;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  padding: 10px 12px;
  border: 1px solid var(--danger, #d33);
  border-radius: 12px;
  background: var(--panel-solid, #fff);
  box-shadow: var(--shadow-lg, 0 8px 24px rgb(0 0 0 / 20%));
  color: var(--text, #111);
  font-size: 12px;
  text-align: center;
}

.route-error-msg {
  max-width: 100%;
  word-break: break-word;
  color: var(--text-dim, #666);
}
</style>
