<script setup>
// 课表悬浮窗：对齐老版 WPF 的三模式、状态文案、专注模式与右键菜单。
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { api } from '../api/client'
import { toMin, ymdOf } from '../views/timetable/constants'

const MODES = ['detailed', 'compact', 'minimal']
const CARD_WIDTH = { detailed: 256, compact: 250, minimal: 98 }
// 窗口 = 卡片本体：老版 WPF AllowsTransparency 真透明，无额外透明边与投影。
// 之前 6px 透明边 + 弥散阴影在深色桌面上会被看成一圈「框」，右键扩窗后更明显。
const CARD_MARGIN = 0

/* 本地预览参数只在 localhost 生效；无 Tauri IPC 时使用 localStorage。 */
const qs = new URLSearchParams(location.search)
const isLocalPreview = ['localhost', '127.0.0.1'].includes(location.hostname)
const preview = (key) => (isLocalPreview ? qs.get(key) : null)

const savedMode = localStorage.getItem('classmemo.float.mode')
const qMode = preview('mode')
const mode = ref(MODES.includes(qMode) ? qMode : MODES.includes(savedMode) ? savedMode : 'detailed')

const savedSimulate = Number(localStorage.getItem('classmemo.float.simulate') || 0)
const qSim = Number(preview('sim') || 0)
const simulateDay = ref(
  qSim >= 1 && qSim <= 5 ? qSim : savedSimulate >= 1 && savedSimulate <= 5 ? savedSimulate : 0,
)
const topMost = ref(localStorage.getItem('classmemo.float.topmost') !== 'false')
const hideFullscreen = ref(localStorage.getItem('classmemo.float.hideFullscreen') !== 'false')
const clampOpacity = (value) => {
  const number = Number(value)
  return Number.isFinite(number) ? Math.min(1, Math.max(0.7, number)) : 1
}
const floatOpacity = ref(clampOpacity(localStorage.getItem('classmemo.float.opacity') ?? 1))
const floatFocusMode = ref(localStorage.getItem('classmemo.float.focus') !== 'false')

function initialNow() {
  const raw = preview('now')
  const match = raw && /^(\d{1,2}):(\d{2})$/.exec(raw)
  if (match) {
    const date = new Date()
    date.setHours(Number(match[1]), Number(match[2]), 0, 0)
    return date
  }
  return new Date()
}

const frozenTime = !!preview('now')
const shotMode = preview('shot') === '1'
const now = ref(initialNow())
const timetable = ref({})
const todaySchool = ref(null)
const error = ref('')
const loaded = ref(false)
const cardEl = ref(null)
const wrapEl = ref(null)
const menuEl = ref(null)
const simMenuEl = ref(null)
const menu = ref(
  preview('menu') === '1' ? { open: true, x: 18, y: 34 } : { open: false, x: 0, y: 0 },
)
const simMenuOpen = ref(false)
const menuPlacement = ref({ left: false, above: false })
const menuOffset = ref({ x: 0, y: 0 })
let menuOriginPosition = null

let tickTimer = null
let reloadTimer = null
let syncTimer = null
let lastDate = ''
let sizeObserver = null
let lastSize = { w: 0, h: 0 }
let lastReportKey = ''
let dragging = false
let dragState = null
let dragFrame = 0
let layoutVersion = 0
let sizeSyncVersion = 0
let resizeChain = Promise.resolve()
let loadController = null
let loadPromise = null
let remoteSyncPromise = null
let remoteSyncQueued = false
let lastRemoteSyncAt = 0
let tickRunning = false
let disposed = false

const focusActive = ref(false)
const topmostBeforeFocus = ref(topMost.value)
const classEndedAt = ref(null)
const lastFocusCheck = ref(0)

function hasIpc() {
  return typeof window.__TAURI_INTERNALS__?.invoke === 'function'
}

async function invokeSafe(cmd, args = {}) {
  try {
    const invoke = window.__TAURI_INTERNALS__?.invoke
    return invoke ? await invoke(cmd, args) : null
  } catch {
    return null
  }
}

// 增量位移：只把「这一帧指针移动了多少」交给 Rust，由 Rust 在当前窗口位置上叠加。
// 不再依赖 screenX 与窗口逻辑坐标的绝对换算，避免多屏 / DPI 缩放下抽搐、不跟手。
function dragDelta(state) {
  const limit = state.pointerType === 'touch' ? 96 : 240
  const clamp = (value) => Math.max(-limit, Math.min(limit, value))
  return {
    dx: clamp(state.latestX - state.sentX),
    dy: clamp(state.latestY - state.sentY),
  }
}

function queueDragFrame(state) {
  if (dragState !== state || !state.dirty || state.movePromise || dragFrame) return
  dragFrame = requestAnimationFrame(() => {
    dragFrame = 0
    if (dragState !== state || !state.dirty || state.movePromise) return
    state.dirty = false
    const delta = dragDelta(state)
    // 触屏 pointer 事件的 screenY 会带 1px 级抖动；死区避免窗口每帧上下抽一下。
    const deadband = state.pointerType === 'touch' ? 1.25 : 0.5
    if (Math.abs(delta.dx) < deadband && Math.abs(delta.dy) < deadband) return
    state.sentX = state.latestX
    state.sentY = state.latestY
    // 同一时刻最多一个 move_by，完成后只发送指针的最新位移。
    state.movePromise = invokeSafe('float_move_by', delta).finally(() => {
      state.movePromise = null
      queueDragFrame(state)
    })
  })
}

// 触屏坐标做 5 点中值滤波：Windows 触摸/触控板在移动窗口时会产生高频上下抖动，
// 鼠标保持原始坐标（鼠标本身稳定，滤波反而会让拖动变钝）。
function updateDragPoint(state, x, y) {
  if (state.pointerType !== 'touch') {
    state.latestX = x
    state.latestY = y
    return
  }
  state.samples.push([x, y])
  if (state.samples.length > 5) state.samples.shift()
  const xs = state.samples.map((point) => point[0]).sort((a, b) => a - b)
  const ys = state.samples.map((point) => point[1]).sort((a, b) => a - b)
  const mid = Math.floor(state.samples.length / 2)
  state.latestX = xs[mid]
  state.latestY = ys[mid]
}

async function onCardPointerDown(event) {
  if (
    dragging || event.isPrimary === false || event.button !== 0 ||
    event.target.closest?.('button, .ctx-menu, .pill, [data-no-drag]')
  ) return
  if (menu.value.open) {
    await closeMenu()
    return
  }
  event.preventDefault()
  const state = {
    pointerId: event.pointerId,
    element: event.currentTarget,
    startX: event.screenX,
    startY: event.screenY,
    latestX: event.screenX,
    latestY: event.screenY,
    sentX: event.screenX,
    sentY: event.screenY,
    pointerType: event.pointerType || 'mouse',
    samples: [[event.screenX, event.screenY]],
    dirty: false,
    moved: false,
    movePromise: null,
  }
  dragState = state
  dragging = true
  try { state.element.setPointerCapture(event.pointerId) } catch { /* 捕获失败仍由窗口级取消兜底 */ }
}

function onCardPointerMove(event) {
  const state = dragState
  if (!state || event.pointerId !== state.pointerId) return
  if (!state.moved) {
    const dx = event.screenX - state.startX
    const dy = event.screenY - state.startY
    if (dx * dx + dy * dy < 16) return
    state.moved = true
  }
  updateDragPoint(state, event.screenX, event.screenY)
  state.dirty = true
  queueDragFrame(state)
}

async function finishDragging() {
  const state = dragState
  if (!state) return
  dragState = null
  dragging = false
  if (dragFrame) cancelAnimationFrame(dragFrame)
  dragFrame = 0
  try {
    if (state.element.hasPointerCapture?.(state.pointerId)) {
      state.element.releasePointerCapture(state.pointerId)
    }
  } catch { /* 浏览器可能已自动释放 */ }
  try {
    // 等最后一帧 IPC 落地后再补发剩余位移，避免旧请求覆盖新位置。
    if (state.movePromise) await state.movePromise
    if (state.dirty) {
      const delta = dragDelta(state)
      if (Math.abs(delta.dx) >= 0.5 || Math.abs(delta.dy) >= 0.5) {
        await invokeSafe('float_move_by', delta)
      }
    }
  } finally {
    // 必须先解除 dragging，再量卡片；任何取消/失焦路径都不能永久冻结 resize。
    await syncSize()
  }
}

function onCardPointerEnd(event) {
  if (event.pointerId === dragState?.pointerId) void finishDragging()
}

function onWindowBlur() {
  void finishDragging()
  void closeMenu()
}

const dayRows = computed(() => {
  const schoolDow = typeof todaySchool.value?.dow === 'number' ? todaySchool.value.dow : 0
  const dow = simulateDay.value || schoolDow
  if (!dow) return []
  return (timetable.value[String(dow)] || []).filter((row) => Array.isArray(row) && row.length >= 4)
})

const nowMinutes = computed(() => now.value.getHours() * 60 + now.value.getMinutes())
const nowSeconds = computed(
  () => now.value.getHours() * 3600 + now.value.getMinutes() * 60 + now.value.getSeconds(),
)
const currentIdx = computed(() =>
  dayRows.value.findIndex(
    (row) => nowMinutes.value >= toMin(row[0]) && nowMinutes.value < toMin(row[1]),
  ),
)
const current = computed(() => (currentIdx.value >= 0 ? dayRows.value[currentIdx.value] : null))
const firstStart = computed(() => (dayRows.value.length ? dayRows.value[0][0] : ''))

const phase = computed(() => {
  if (error.value) return 'error'
  if (!dayRows.value.length) return 'off'
  if (current.value) return 'in'
  if (nowMinutes.value < toMin(firstStart.value)) return 'before'
  return 'after'
})

const displayName = computed(() => {
  if (!current.value) return ''
  const name = String(current.value[2] || '')
  const leftSeconds = toMin(current.value[1]) * 60 - nowSeconds.value
  return name.includes('大课间') && leftSeconds <= 5 * 60 ? '眼保健操' : name
})

const title = computed(() => {
  if (error.value) return '课表不可用'
  if (!loaded.value) return '正在读取课表…'
  if (phase.value === 'in') return displayName.value
  if (phase.value === 'before') return '课前'
  if (phase.value === 'after') return '已放学'
  if (phase.value === 'off') return '今天无课'
  return '课表不可用'
})

function fmtCountdown(totalSeconds) {
  const seconds = Math.max(0, Math.round(totalSeconds))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

const remainingText = computed(() => {
  if (phase.value === 'in' && current.value) {
    return fmtCountdown(toMin(current.value[1]) * 60 - nowSeconds.value)
  }
  if (phase.value === 'before' && firstStart.value) {
    return fmtCountdown(toMin(firstStart.value) * 60 - nowSeconds.value)
  }
  return ''
})

const statusKey = computed(() => {
  if (phase.value === 'error') return 'error'
  if (phase.value === 'off') return 'none'
  if (phase.value === 'before') return 'before'
  if (phase.value === 'after') return 'done'
  return current.value?.[3] === 'lesson' ? 'class' : 'break'
})

const accent = computed(
  () =>
    ({
      class: '#6B21A8',
      break: '#FF9500',
      before: '#0A84FF',
      done: '#8E8E93',
      none: '#B8BDC3',
      error: '#E5484D',
    })[statusKey.value] || '#B8BDC3',
)

const progress = computed(() => {
  if (phase.value === 'in' && current.value) {
    const start = toMin(current.value[0])
    const end = toMin(current.value[1])
    if (end <= start) return 0
    return Math.min(1, Math.max(0, (nowMinutes.value - start) / (end - start)))
  }
  return phase.value === 'after' ? 1 : 0
})

const nextClass = computed(() => {
  const endOfNow = nowSeconds.value
  return (
    dayRows.value.find(
      (row) =>
        row[3] === 'lesson' && row !== current.value && toMin(row[1]) * 60 > endOfNow,
    ) || null
  )
})

const nextClassText = computed(() => {
  if (nextClass.value) return `下一节 · ${nextClass.value[2]}  ${nextClass.value[0]}`
  if (phase.value === 'in') return '今日课程已结束'
  return '今日无课表'
})

const simPrefix = computed(() => {
  if (!simulateDay.value) return ''
  const actual = now.value.getDay() === 0 ? 7 : now.value.getDay()
  if (simulateDay.value === actual) return ''
  return `模拟周${'一二三四五'[simulateDay.value - 1]} · `
})

const remainingMinutes = computed(() => {
  if (phase.value !== 'in' || !current.value) return 0
  return Math.max(0, Math.ceil((toMin(current.value[1]) * 60 - nowSeconds.value) / 60))
})

const statusTitle = computed(() => {
  if (!loaded.value) return '课表悬浮窗'
  if (phase.value === 'in') return `${displayName.value} · 剩 ${remainingMinutes.value} 分钟`
  if (phase.value === 'before') {
    return nextClass.value ? `课前 · 下节 ${nextClass.value[2]}` : '课前'
  }
  if (phase.value === 'after') return '今日已放学'
  if (phase.value === 'off') return '今天没有课表'
  return '课表不可用'
})

const statusTooltip = computed(() => {
  const weekday = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'][now.value.getDay()]
  const time = `${String(now.value.getHours()).padStart(2, '0')}:${String(now.value.getMinutes()).padStart(2, '0')}`
  let text = `${simPrefix.value}${weekday}  ${time}`
  if (phase.value === 'in' && current.value) {
    text += `\n当前：${current.value[2]} (${current.value[0]}-${current.value[1]})`
    text += `\n剩余：${remainingMinutes.value} 分钟`
  }
  if (nextClass.value) text += `\n下一节：${nextClass.value[2]} ${nextClass.value[0]}`
  return text
})

async function reportStatus() {
  if (dragging || !hasIpc()) return
  const titleText = simPrefix.value + statusTitle.value
  const tooltipText = statusTooltip.value
  const reportKey = JSON.stringify([titleText, tooltipText])
  if (reportKey === lastReportKey) return
  lastReportKey = reportKey
  await invokeSafe('float_report_status', { title: titleText, tooltip: tooltipText })
}

function resizeNative(w, h) {
  // 菜单放大与关闭缩小必须 FIFO；否则晚完成的大 resize 会覆盖关闭请求。
  const request = resizeChain.then(() => disposed ? null : invokeSafe('float_resize', { w, h }))
  resizeChain = request.catch(() => {})
  return request
}

async function syncSize() {
  if (disposed || dragging || menu.value.open) return
  const version = ++sizeSyncVersion
  await nextTick()
  // 关闭菜单/模式切换产生的新请求会使旧测量失效，防止大窗口 HRGN 回写。
  if (disposed || version !== sizeSyncVersion || dragging || menu.value.open) return
  // 必须量「卡片本体」而不是 wrap：wrap 在文档流里会随窗口宽度变化，
  // 用窗口宽回写会自锁（关菜单缩不回、右侧突出一截）。卡片宽度由模式固定。
  const element = cardEl.value
  if (!element) return
  const rect = element.getBoundingClientRect()
  const w = Math.ceil(rect.width) || (CARD_WIDTH[mode.value] || 256) + CARD_MARGIN * 2
  const h = Math.ceil(rect.height) || 94
  if (Math.abs(w - lastSize.w) < 0.5 && Math.abs(h - lastSize.h) < 0.5) return
  lastSize = { w, h }
  await resizeNative(w, h)
}

async function applyMode(nextMode) {
  const normalized = MODES.includes(nextMode) ? nextMode : 'detailed'
  await closeMenu()
  await invokeSafe('float_set_mode', {
    mode: normalized,
    w: (CARD_WIDTH[normalized] || 256) + CARD_MARGIN * 2,
    h: lastSize.h || 94,
  })
  mode.value = normalized
  localStorage.setItem('classmemo.float.mode', normalized)
  lastSize = { w: 0, h: 0 }
  await syncSize()
}

async function setTopMost(enabled) {
  await invokeSafe('float_set_topmost', { enabled })
  topMost.value = enabled
  localStorage.setItem('classmemo.float.topmost', String(enabled))
}

async function toggleTopMost() {
  await setTopMost(!topMost.value)
}

async function toggleHideFullscreen() {
  const enabled = !hideFullscreen.value
  await invokeSafe('float_set_hide_in_fullscreen', { enabled })
  hideFullscreen.value = enabled
  localStorage.setItem('classmemo.float.hideFullscreen', String(enabled))
}

async function setSimulateDay(day) {
  const normalized = day >= 1 && day <= 5 ? day : 0
  await invokeSafe('float_set_simulate', { day: normalized })
  simulateDay.value = normalized
  localStorage.setItem('classmemo.float.simulate', String(normalized))
  await closeMenu()
}

async function exitFocus() {
  if (!focusActive.value) return
  focusActive.value = false
  classEndedAt.value = null
  await applyMode('detailed')
  await setTopMost(topmostBeforeFocus.value)
}

async function tickFocus() {
  if (dragging) return
  const timestamp = Date.now()
  if (!floatFocusMode.value) {
    if (focusActive.value) await exitFocus()
    return
  }

  const inClass = phase.value === 'in' && current.value?.[3] === 'lesson'
  if (inClass && !focusActive.value) {
    topmostBeforeFocus.value = topMost.value
    focusActive.value = true
    classEndedAt.value = null
    lastFocusCheck.value = timestamp
    await applyMode('minimal')
    await setTopMost(true)
  }

  if (focusActive.value && inClass) classEndedAt.value = null
  if (focusActive.value && !inClass) {
    if (classEndedAt.value === null) {
      classEndedAt.value = timestamp
    } else if (timestamp - classEndedAt.value >= 60_000) {
      await exitFocus()
      return
    }
  }

  if (focusActive.value && timestamp - lastFocusCheck.value >= 30_000) {
    lastFocusCheck.value = timestamp
    await invokeSafe('float_focus_show', { topmost: true })
  }
}

async function resizeMenuWindow(version = layoutVersion) {
  await nextTick()
  if (disposed || version !== layoutVersion || !menu.value.open || !menuEl.value) return
  const cardRect = cardEl.value?.getBoundingClientRect()
  const menuRect = menuEl.value.getBoundingClientRect()
  const subRect = simMenuOpen.value ? simMenuEl.value?.getBoundingClientRect() : null
  if (!cardRect) return
  const cardWidth = Math.ceil(cardRect.width) || (CARD_WIDTH[mode.value] || 256)
  const cardHeight = Math.ceil(cardRect.height) || 94
  const menuWidth = Math.ceil(menuRect.width || 156)
  const menuHeight = Math.ceil(menuRect.height || 300)
  const subWidth = Math.ceil(subRect?.width || 0)
  const naturalWidth = menuWidth + subWidth + CARD_MARGIN * 2
  const naturalHeight = cardHeight + menuHeight + 2 + CARD_MARGIN * 2
  const screen = window.screen || {}
  const originX = Number.isFinite(window.screenLeft) ? window.screenLeft : 0
  const originY = Number.isFinite(window.screenTop) ? window.screenTop : 0
  const areaLeft = Number.isFinite(screen.availLeft) ? screen.availLeft : Math.min(0, originX)
  const areaTop = Number.isFinite(screen.availTop) ? screen.availTop : Math.min(0, originY)
  const areaWidth = Number.isFinite(screen.availWidth) ? screen.availWidth : window.innerWidth
  const areaHeight = Number.isFinite(screen.availHeight) ? screen.availHeight : window.innerHeight
  const cardX = originX + cardRect.left
  const cardY = originY + cardRect.top
  menuPlacement.value = {
    left: cardX + Math.max(cardWidth, naturalWidth) > areaLeft + areaWidth,
    above: cardY + naturalHeight > areaTop + areaHeight,
  }
  await nextTick()
  if (disposed || version !== layoutVersion || !menu.value.open) return

  // 翻转后再量一次真实边界；子菜单也参与联合边界，避免只翻主菜单仍被裁切。
  const placedCard = cardEl.value.getBoundingClientRect()
  const placedMenu = menuEl.value.getBoundingClientRect()
  const placedSub = simMenuOpen.value ? simMenuEl.value?.getBoundingClientRect() : null
  const left = Math.min(0, placedMenu.left - placedCard.left, placedSub ? placedSub.left - placedCard.left : 0)
  const top = Math.min(0, placedMenu.top - placedCard.top, placedSub ? placedSub.top - placedCard.top : 0)
  const right = Math.max(placedCard.width, placedMenu.right - placedCard.left, placedSub ? placedSub.right - placedCard.left : 0)
  const bottom = Math.max(placedCard.height, placedMenu.bottom - placedCard.top, placedSub ? placedSub.bottom - placedCard.top : 0)
  // 客户区不能绘制到自身左上角之外：向左/上翻转时，把卡片移入扩展后的窗口。
  // 菜单与卡片一起 transform，内容在屏幕上的相对位置保持不变。
  menuOffset.value = {
    x: Math.max(0, -left),
    y: Math.max(0, -top),
  }
  await nextTick()
  if (disposed || version !== layoutVersion || !menu.value.open) return
  const w = Math.ceil(right - left) + CARD_MARGIN * 2
  const h = Math.ceil(bottom - top) + CARD_MARGIN * 2
  lastSize = { w, h }
  await resizeNative(w, h)
  if (disposed || version !== layoutVersion || !menu.value.open) return

  // 工作区放不下整个联合区域时，平移原生浮窗而不是继续放大透明窗口。
  // 新原点 = 原原点 + 菜单相对卡片的负偏移；卡片 transform 会保持其屏幕位置。
  // Rust 端会按目标显示器工作区做最终钳制（包括负坐标扩展屏）。
  const x = Math.max(areaLeft, Math.min(originX + left, areaLeft + areaWidth - w))
  const y = Math.max(areaTop, Math.min(originY + top, areaTop + areaHeight - h))
  if (Math.abs(x - originX) > 0.5 || Math.abs(y - originY) > 0.5) {
    await invokeSafe('float_set_position', { x, y })
  }
}

async function openMenu() {
  const version = ++layoutVersion
  if (!menu.value.open) {
    menuOriginPosition = {
      x: Number.isFinite(window.screenLeft) ? window.screenLeft : 0,
      y: Number.isFinite(window.screenTop) ? window.screenTop : 0,
    }
  }
  menu.value.open = true
  simMenuOpen.value = false
  await resizeMenuWindow(version)
}

async function toggleSimMenu() {
  const version = ++layoutVersion
  simMenuOpen.value = !simMenuOpen.value
  await resizeMenuWindow(version)
}

async function closeMenu() {
  if (!menu.value.open) return
  const version = ++layoutVersion
  ++sizeSyncVersion
  const returnPosition = menuOriginPosition
  menuOriginPosition = null
  menu.value.open = false
  simMenuOpen.value = false
  menuOffset.value = { x: 0, y: 0 }
  lastSize = { w: 0, h: 0 }
  await syncSize()
  // 先缩回卡片，再恢复打开菜单前的原生位置，避免关闭后卡片跳到屏幕另一处。
  if (!disposed && version === layoutVersion && returnPosition) {
    await invokeSafe('float_set_position', returnPosition)
  }
}

async function hide() {
  await closeMenu()
  await invokeSafe('float_hide')
}

async function openSettings() {
  await closeMenu()
  invokeSafe('float_open_settings')
}

async function exitApp() {
  await closeMenu()
  await invokeSafe('app_exit')
}

function onWindowPointerDown(event) {
  if (menu.value.open && !event.target.closest?.('.ctx-menu')) void closeMenu()
}

function load() {
  if (disposed) return Promise.resolve()
  if (loadPromise) return loadPromise
  const controller = new AbortController()
  loadController = controller
  const timeout = setTimeout(() => controller.abort(), 10_000)
  loadPromise = (async () => {
    try {
      const response = await api.get('/api/timetable', { noAuthRedirect: true, signal: controller.signal })
      if (disposed || controller.signal.aborted) return
      timetable.value = response.timetable && typeof response.timetable === 'object' ? response.timetable : {}
      todaySchool.value = response.todaySchoolDay || null
      error.value = ''
    } catch (cause) {
      if (disposed) return
      error.value = cause?.name === 'AbortError' ? '连接超时' : cause?.needLogin ? '请先登录班级平台' : cause?.message || '连接失败'
    } finally {
      clearTimeout(timeout)
      if (!disposed) loaded.value = true
      if (loadController === controller) loadController = null
      loadPromise = null
    }
  })()
  return loadPromise
}

function syncRemoteState() {
  if (disposed || !hasIpc()) return Promise.resolve()
  if (remoteSyncPromise) {
    remoteSyncQueued = true
    return remoteSyncPromise
  }
  remoteSyncPromise = (async () => {
    lastRemoteSyncAt = Date.now()
    const state = await invokeSafe('get_state')
    if (disposed || !state || typeof state !== 'object') return

    let modeChanged = false
    if (typeof state.floatMode === 'string') {
      const nextMode = MODES.includes(state.floatMode) ? state.floatMode : 'detailed'
      if (nextMode !== mode.value) {
        mode.value = nextMode
        localStorage.setItem('classmemo.float.mode', nextMode)
        modeChanged = true
      }
    }
    if (typeof state.floatTopmost === 'boolean' && state.floatTopmost !== topMost.value) {
      topMost.value = state.floatTopmost
      localStorage.setItem('classmemo.float.topmost', String(state.floatTopmost))
    }
    if (typeof state.hideInFullscreen === 'boolean' && state.hideInFullscreen !== hideFullscreen.value) {
      hideFullscreen.value = state.hideInFullscreen
      localStorage.setItem('classmemo.float.hideFullscreen', String(state.hideInFullscreen))
    }
    if (state.floatOpacity !== undefined) {
      const opacity = clampOpacity(state.floatOpacity)
      if (opacity !== floatOpacity.value) {
        floatOpacity.value = opacity
        localStorage.setItem('classmemo.float.opacity', String(opacity))
      }
    }
    if (typeof state.floatFocusMode === 'boolean' && state.floatFocusMode !== floatFocusMode.value) {
      floatFocusMode.value = state.floatFocusMode
      localStorage.setItem('classmemo.float.focus', String(state.floatFocusMode))
    }
    if (state.floatSimulateDay !== undefined) {
      const day = Number(state.floatSimulateDay)
      const normalized = Number.isInteger(day) && day >= 1 && day <= 5 ? day : 0
      if (normalized !== simulateDay.value) {
        simulateDay.value = normalized
        localStorage.setItem('classmemo.float.simulate', String(normalized))
      }
    }

    if (modeChanged) {
      await closeMenu()
      lastSize = { w: 0, h: 0 }
      await syncSize()
    }
  })().finally(() => {
    remoteSyncPromise = null
    if (remoteSyncQueued && !disposed) {
      remoteSyncQueued = false
      void syncRemoteState()
    }
  })
  return remoteSyncPromise
}

async function tick() {
  if (disposed || tickRunning) return
  tickRunning = true
  try {
    if (!frozenTime) now.value = new Date()
    const date = ymdOf(now.value)
    if (date !== lastDate) {
      lastDate = date
      if (!frozenTime) void load()
    }
    await tickFocus()
    await reportStatus()
  } finally {
    tickRunning = false
  }
}

function onFloatVisibilityChange() {
  if (document.visibilityState === 'visible') void syncRemoteState()
}

let dprMq = null
function onDprChange() {
  dprMq?.removeEventListener('change', onDprChange)
  // DPI / 显示器缩放变了：强制让 Rust 端按新缩放重设窗口圆角裁剪
  // （同尺寸的 float_resize 也会重设 HRGN），跨显示器拖动 / 改缩放都覆盖。
  if (!dragging) {
    if (menu.value.open) void resizeMenuWindow()
    else if (lastSize.w > 0) void resizeNative(lastSize.w, lastSize.h)
  }
  dprMq = window.matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`)
  dprMq.addEventListener('change', onDprChange)
}

onMounted(() => {
  lastDate = ymdOf(now.value)
  if (window.ResizeObserver && cardEl.value) {
    sizeObserver = new ResizeObserver(() => syncSize())
    sizeObserver.observe(cardEl.value)
  }
  if (!shotMode) {
    tickTimer = setInterval(tick, 1000)
    reloadTimer = setInterval(load, 5 * 60 * 1000)
    if (hasIpc()) {
      // 获得焦点/重新可见时由事件立即同步；后台每秒检查到期时间，最多 10 秒一次。
      syncTimer = setInterval(() => {
        if (document.visibilityState === 'hidden' && Date.now() - lastRemoteSyncAt >= 10_000) {
          void syncRemoteState()
        }
      }, 1000)
    }
  }
  window.addEventListener('pointerdown', onWindowPointerDown)
  window.addEventListener('blur', onWindowBlur)
  window.addEventListener('focus', syncRemoteState)
  document.addEventListener('visibilitychange', onFloatVisibilityChange)
  onDprChange()

  void syncRemoteState()
  void load()
  void syncSize()
  void reportStatus()
})

onBeforeUnmount(() => {
  disposed = true
  ++layoutVersion
  ++sizeSyncVersion
  if (dragFrame) cancelAnimationFrame(dragFrame)
  dragFrame = 0
  dragState = null
  dragging = false
  loadController?.abort()
  clearInterval(tickTimer)
  clearInterval(reloadTimer)
  clearInterval(syncTimer)
  sizeObserver?.disconnect()
  window.removeEventListener('pointerdown', onWindowPointerDown)
  window.removeEventListener('blur', onWindowBlur)
  window.removeEventListener('focus', syncRemoteState)
  document.removeEventListener('visibilitychange', onFloatVisibilityChange)
  dprMq?.removeEventListener('change', onDprChange)
})
</script>

<template>
  <div
    ref="wrapEl"
    class="wrap"
    :class="{ 'menu-open': menu.open }"
    :style="{ transform: `translate(${menuOffset.x}px, ${menuOffset.y}px)` }"
    @contextmenu.prevent="openMenu"
  >
    <div
      ref="cardEl"
      class="card"
      :class="`m-${mode}`"
      :style="{ '--accent': accent, width: CARD_WIDTH[mode] + 'px', opacity: floatOpacity }"
      @pointerdown="onCardPointerDown"
      @pointermove="onCardPointerMove"
      @pointerup="onCardPointerEnd"
      @pointercancel="onCardPointerEnd"
      @lostpointercapture="onCardPointerEnd"
    >
      <div class="row1">
        <span v-if="mode !== 'minimal'" class="dot" :class="statusKey" />
        <span class="name" :title="title">{{ title }}</span>
        <template v-if="mode !== 'minimal'">
          <span class="sep" />
          <span class="remain" :class="statusKey">{{ remainingText }}</span>
        </template>
        <span class="grow" />
        <span v-if="mode !== 'minimal'" class="btns">
          <button v-if="mode === 'compact'" class="ico" title="切换 详细/精简" @click.stop="applyMode('detailed')">◧</button>
          <button v-if="mode === 'compact'" class="ico" title="设置" @click.stop="openSettings">⚙</button>
          <button class="ico pin" :class="{ on: topMost }" title="窗口置顶" @click.stop="toggleTopMost">📌</button>
          <button class="ico" title="隐藏到托盘" @click.stop="hide">—</button>
        </span>
      </div>

      <div v-if="mode === 'detailed'" class="progress"><i :style="{ width: progress * 100 + '%' }" /></div>

      <div v-if="mode === 'detailed'" class="row2">
        <span class="pill" :title="nextClassText">{{ nextClassText }}</span>
        <span class="grow" />
        <button class="ico" title="切换 详细/精简" @click.stop="applyMode('compact')">◨</button>
        <button class="ico" title="设置" @click.stop="openSettings">⚙</button>
      </div>

      <div v-if="mode === 'minimal'" class="minimal-remain" :class="statusKey">{{ remainingText }}</div>
    </div>

    <div
      v-if="menu.open"
      ref="menuEl"
      class="ctx-menu"
      :class="{ 'flip-x': menuPlacement.left, 'flip-y': menuPlacement.above }"
      @pointerdown.stop
    >
      <button class="mi" @click.stop="applyMode('detailed')"><i>{{ mode === 'detailed' ? '✓' : '' }}</i>详细</button>
      <button class="mi" @click.stop="applyMode('compact')"><i>{{ mode === 'compact' ? '✓' : '' }}</i>精简</button>
      <button class="mi" @click.stop="applyMode('minimal')"><i>{{ mode === 'minimal' ? '✓' : '' }}</i>极简</button>
      <div class="msep" />
      <div class="sub-wrap">
        <button class="mi sub-toggle" @click.stop="toggleSimMenu">
          <i />模拟课表<span class="arrow">{{ simMenuOpen ? '▾' : '▸' }}</span>
        </button>
        <div v-if="simMenuOpen" ref="simMenuEl" class="ctx-menu ctx-sub" @pointerdown.stop>
          <button class="mi" @click.stop="setSimulateDay(0)"><i>{{ simulateDay === 0 ? '✓' : '' }}</i>跟随今天</button>
          <div class="msep" />
          <button v-for="day in 5" :key="day" class="mi" @click.stop="setSimulateDay(day)">
            <i>{{ simulateDay === day ? '✓' : '' }}</i>周{{ '一二三四五'[day - 1] }}
          </button>
        </div>
      </div>
      <div class="msep" />
      <button class="mi" @click.stop="openSettings"><i />设置…</button>
      <button class="mi" @click.stop="toggleTopMost(); closeMenu()"><i>{{ topMost ? '✓' : '' }}</i>窗口置顶</button>
        <button class="mi" title="全屏或放映时只隐藏任务栏条目，浮窗保持显示" @click.stop="toggleHideFullscreen(); closeMenu()"><i>{{ hideFullscreen ? '✓' : '' }}</i>全屏时隐藏任务栏信息</button>
      <div class="msep" />
      <button class="mi" @click.stop="hide"><i />隐藏到托盘</button>
      <button class="mi" @click.stop="exitApp"><i />退出</button>
    </div>
  </div>
</template>

<style scoped>
.wrap {
  position: relative;
  display: inline-block;
  padding: 0;
  box-sizing: border-box;
}
.card {
  box-sizing: border-box;
  padding: 0;
  background: #fcfcfd;
  border: 1px solid #e8e8ec;
  border-radius: 12px;
  box-shadow: none;
  color: #1d1f20;
  user-select: none;
  -webkit-user-drag: none;
  touch-action: none;
  overflow: hidden;
  cursor: default;
  position: relative;
}
.row1 { display: flex; align-items: center; gap: 0; margin: 5px 3px 5px 11px; }
.dot { width: 7px; height: 7px; border-radius: 50%; background: var(--accent); flex: none; margin: 0 7px 0 1px; }
.name {
  font-size: 15px; font-weight: 700; line-height: 1;
  max-width: 118px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
  color: #1d1f20;
}
.sep { width: 1px; height: 13px; background: #e5e7eb; margin: 0 8px; flex: none; }
.remain { font-size: 13px; font-weight: 600; color: var(--accent); white-space: nowrap; }
.grow { flex: 1; min-width: 4px; }
.btns { display: flex; align-items: center; gap: 1px; flex: none; }
.ico {
  width: 23px; height: 20px; padding: 0; border: 0; border-radius: 6px;
  background: transparent; color: #9aa0a6; font-size: 12.5px; line-height: 1;
  cursor: pointer; display: inline-flex; align-items: center; justify-content: center;
}
.ico:hover { background: rgba(29, 31, 36, .10); color: #202124; }
.ico.pin { color: #b9bdc2; }
.ico.pin.on { color: #0a84ff; }

.progress { height: 4px; margin: 3px 11px 0; background: #edeff2; border-radius: 2px; overflow: hidden; }
.progress i { display: block; height: 100%; background: var(--accent); border-radius: 2px; transition: width .5s linear; }

.row2 { display: flex; align-items: center; gap: 4px; margin: 5px 3px 6px 11px; }
.pill {
  font-size: 12px; color: #5f6368; background: #f1f2f4; border-radius: 9px;
  padding: 2.5px 8px; max-width: 168px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}

.minimal-remain { font-size: 14px; font-weight: 600; margin: 2px 11px 7px; text-align: left; color: var(--accent); }
.m-minimal .name { max-width: 80px; }

.ctx-menu {
  position: absolute; z-index: 50; left: 0; top: 100%; margin-top: 2px;
  min-width: 156px;
  background: #fff; border: 1px solid #e2e4e8; border-radius: 8px;
  box-shadow: none; padding: 4px;
  box-sizing: border-box;
  font-size: 12.5px; color: #202124;
}
.mi {
  display: flex; align-items: center; gap: 6px; width: 100%; box-sizing: border-box;
  border: 0; background: transparent; padding: 6px 8px; border-radius: 5px;
  text-align: left; font-size: 12.5px; color: #202124; cursor: pointer;
}
.mi:hover { background: #f1f3f5; }
.mi i { width: 12px; font-style: normal; color: #0a84ff; flex: none; }
.msep { height: 1px; background: #eceef1; margin: 4px 2px; }
.sub-wrap { position: relative; }
.sub-toggle .arrow { margin-left: auto; color: #8a9099; }
.ctx-sub { left: 100%; top: -5px; margin-top: 0; min-width: 132px; }
.ctx-menu.flip-x { left: auto; right: 0; }
.ctx-menu.flip-x .ctx-sub { left: auto; right: 100%; }
.ctx-menu.flip-y { top: auto; bottom: 100%; margin-top: 0; margin-bottom: 2px; }
.ctx-menu.flip-y .ctx-sub { top: auto; bottom: -5px; }
</style>
