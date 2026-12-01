<script setup>
import { computed, watch, onMounted, onBeforeUnmount } from 'vue'
import { useRoute } from 'vue-router'
import AppLayout from './layouts/AppLayout.vue'
import ToastHost from './components/ToastHost.vue'
import { useAuthStore } from './stores/auth'
import { useUiStore } from './stores/ui'
import { useUnreadStore } from './stores/unread'
import { connectWs, disconnectWs, onWs } from './ws'
import { invalidateMemoCache } from './views/home/homeData'
import { api } from './api/client'

const route = useRoute()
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

// 登录后建立 WebSocket 广播连接，登出后断开
watch(
  () => auth.isLogin,
  (yes) => (yes ? connectWs() : disconnectWs()),
)
// 未捕获错误兜底：原生错误文案（如 "X is not a function"）看不出出处，
// 这里把消息 + 出错的脚本文件一起显示出来，线上排查一眼定位。
function reportError(kind, message, source) {
  const where = source ? ` @ ${String(source).split('/').pop()}` : ''
  console.error(`[${kind}] ${message}${where}`, source || '')
  try {
    const list = JSON.parse(localStorage.getItem('classmemo.errors') || '[]')
    list.unshift({ kind, message: String(message).slice(0, 200), where: where.slice(0, 80), at: Date.now() })
    localStorage.setItem('classmemo.errors', JSON.stringify(list.slice(0, 20)))
  } catch { /* 隐私模式忽略 */ }
  ui.toast(`${kind}: ${String(message).slice(0, 60)}${where}`, 'err')
}

function onWindowError(event) {
  reportError('页面异常', event.message || '未知错误', event.filename)
}

function onWindowRejection(event) {
  const reason = event.reason
  reportError('未处理的 Promise', (reason && reason.message) || String(reason), '')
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
})
onBeforeUnmount(() => {
  window.removeEventListener('error', onWindowError)
  window.removeEventListener('unhandledrejection', onWindowRejection)
  window.removeEventListener('scroll', onScroll)
  reducedTransparency.removeEventListener('change', onScroll)
  if (scrollRaf) cancelAnimationFrame(scrollRaf)
  if (perfRaf) cancelAnimationFrame(perfRaf)
  if (offDm) offDm()
  if (offMemo) offMemo()
  if (offLong) offLong()
})
</script>

<template>
  <router-view v-if="bare" />
  <AppLayout v-else />
  <ToastHost />
</template>
