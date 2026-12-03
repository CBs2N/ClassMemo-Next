<script setup>
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { api } from '../api/client'
import { useAuthStore } from '../stores/auth'
import { useUiStore } from '../stores/ui'
import { onWs, onWsReconnect } from '../ws'
import dinoSprite from '../assets/dino/offline-sprite-2x.png'

const auth = useAuthStore()
const ui = useUiStore()

const W = 960
const H = 240
const GROUND = 210
const DINO_W = 84
const DINO_H = 90
const DUCK_W = 112
const DUCK_H = 60
// 下蹲精灵内容只占源图裁剪区 y=40..89（共 94px），画到 60px 高后可见部分在 dino.y+25..+57。
// 碰撞箱按可见像素收紧，避免「看着没碰到却判死」。
const DUCK_HIT_OFFSET_Y = 24
const DUCK_HIT_H = 34
const GRAVITY = 2600
const JUMP = -900
const BASE_SPEED = 480
// 最高 5.0x：20000 分之后封顶，后段爬升很慢，不会突然失控。
const MAX_SPEED = BASE_SPEED * 5
// 速度倍率曲线（分数 → 倍率）：
//   0~1000 分只从 1.00x 爬到 1.02x，开局几乎不提速；
//   2000 分约 1.45x，2500 分约 2.15x，3500 分约 2.80x；
//   之后继续放缓爬升，9000 分 4.00x，20000 分才封顶 5.00x。
const SPEED_KNOTS = [
  [0, 1],
  [1000, 1.02],
  [2000, 1.45],
  [2500, 2.15],
  [3500, 2.8],
  [5000, 3.3],
  [9000, 4],
  [14000, 4.55],
  [20000, 5],
]
const RENDER_SCALE = 2
const GROUND_PATTERN_W = 1200

const canvas = ref(null)
const gameCard = ref(null)
const status = ref('ready')
const score = ref(0)
const speed = ref(BASE_SPEED)
const localBest = ref(Number(localStorage.getItem(`classmemo.dino.best.${auth.user?.id || 'guest'}`) || 0))
const rows = ref([])
const myBest = ref(0)
const myRank = ref(null)
// 班级累计总分：全班每一局都累加，默认缩写成 12.3K / 1.2M / 3.4B，点一下看完整数字。
const totalScore = ref(0)
const showTotalFull = ref(false)
const loading = ref(true)
const submitting = ref(false)
const submitFailed = ref(false)
const loadError = ref('')
const showAll = ref(false)
const isFullscreen = ref(false)
const immersive = ref(false)
const coarsePointer = ref(false)

let ctx = null
let sprite = null
let raf = 0
let lastTime = 0
let elapsed = 0
// 分数累加器（浮点），按「当前速度对应的上分速率」累加后取整。
let scoreAcc = 0
let spawnTimer = 1.2
let groundOffset = 0
let obstacles = []
let clouds = []
let dino = { x: 80, y: GROUND - DINO_H, vy: 0, ducking: false }
let loadVersion = 0
let wsTimer = null
let offWs = null
let offReconnect = null
let offFullscreen = null
let offOrientation = null
let submitted = false
let resumeAfterRotate = false

const statusText = computed(() => ({
  ready: '按空格 / 点击屏幕开始',
  running: '空格或上箭头跳跃 · ↓ 下蹲',
  paused: '已暂停',
  over: '本局结束',
}[status.value]))
const speedText = computed(() => `速度 ${(speed.value / BASE_SPEED).toFixed(1)}x`)
const totalText = computed(() => {
  const value = Math.max(0, totalScore.value)
  if (showTotalFull.value) return value.toLocaleString('en-US')
  if (value < 1000) return String(value)
  const units = [
    [1e9, 'B'],
    [1e6, 'M'],
    [1e3, 'K'],
  ]
  for (const [base, suffix] of units) {
    if (value >= base) {
      const scaled = (value / base).toFixed(1).replace(/\.0$/, '')
      return `${scaled}${suffix}`
    }
  }
  return String(value)
})
const topRows = computed(() => rows.value.slice(0, 3))
const restRows = computed(() => rows.value.slice(3))

async function loadLeaderboard() {
  const version = ++loadVersion
  loading.value = true
  loadError.value = ''
  try {
    const data = await api.get('/api/dino/leaderboard')
    if (version !== loadVersion) return
    rows.value = Array.isArray(data.rows) ? data.rows : []
    myBest.value = Number(data.myBest || 0)
    myRank.value = data.myRank == null ? null : Number(data.myRank)
    totalScore.value = Number(data.totalScore || 0)
  } catch (e) {
    if (version === loadVersion) loadError.value = e.message || '排行榜加载失败'
  } finally {
    if (version === loadVersion) loading.value = false
  }
}

function queueLeaderboardRefresh() {
  clearTimeout(wsTimer)
  wsTimer = setTimeout(loadLeaderboard, 250)
}

async function submitScore() {
  if (submitted || submitting.value) return
  submitted = true
  submitting.value = true
  submitFailed.value = false
  try {
    const data = await api.post('/api/dino/score', { score: score.value })
    myBest.value = Number(data.best || 0)
    myRank.value = data.rank == null ? null : Number(data.rank)
    if (data.totalScore != null) totalScore.value = Number(data.totalScore)
    await loadLeaderboard()
  } catch (e) {
    submitted = false
    submitFailed.value = true
    ui.toast(e.message || '成绩提交失败', 'err')
  } finally {
    submitting.value = false
  }
}

function resetWorld() {
  elapsed = 0
  scoreAcc = 0
  score.value = 0
  speed.value = BASE_SPEED
  spawnTimer = 1.2
  groundOffset = 0
  obstacles = []
  clouds = [
    { x: 120, y: 42 },
    { x: 410, y: 72 },
    { x: 760, y: 30 },
  ]
  dino = { x: 80, y: GROUND - DINO_H, vy: 0, ducking: false }
  duckHeld = false
  submitted = false
  submitFailed.value = false
}

function startGame() {
  if (status.value === 'paused') {
    resumeGame()
    return
  }
  resetWorld()
  status.value = 'running'
  lastTime = performance.now()
  cancelAnimationFrame(raf)
  raf = requestAnimationFrame(frame)
}

function jump() {
  if (status.value === 'ready' || status.value === 'over') {
    startGame()
    return
  }
  if (status.value === 'paused') {
    resumeGame()
    return
  }
  if (dino.ducking) setDuck(false)
  if (dino.y >= GROUND - DINO_H - 0.5) dino.vy = JUMP
}

function setDuck(enabled) {
  if (!enabled) {
    // 暂停时松手也要退出下蹲，避免恢复后角色一直保持矮姿态。
    if (dino.ducking && dino.y >= GROUND - DUCK_H - 0.5) dino.y = GROUND - DINO_H
    dino.ducking = false
    return
  }
  if (status.value !== 'running' || dino.y < GROUND - DINO_H - 0.5) return
  dino.ducking = true
  dino.y = GROUND - DUCK_H
}

// 下蹲键按住期间一直保持“想蹲”的意图：空中按下会加速落地，落地那一帧自动接上下蹲。
// 这样第一下按在跳跃途中也不会像没反应，不需要按第二次。
let duckHeld = false

function pressDuck(event) {
  if (event) event.preventDefault()
  if (status.value !== 'running') return
  duckHeld = true
  // 空中按 ↓：快速下坠（和 Google Dino 一致），落地立刻进入下蹲。
  if (dino.y < GROUND - DINO_H - 0.5) dino.vy = Math.max(dino.vy, 1400)
  setDuck(true)
  // 指针在按钮外抬起也能结束下蹲。
  window.addEventListener('pointerup', releaseDuck, { once: true })
  window.addEventListener('pointercancel', releaseDuck, { once: true })
}

function releaseDuck() {
  duckHeld = false
  setDuck(false)
}

// 移动端点画面时清掉按钮残留焦点，避免 Android WebView 描出蓝色焦点框。
function stagePointerDown() {
  const active = document.activeElement
  if (active && active !== document.body && typeof active.blur === 'function') active.blur()
  jump()
}

function pauseGame() {
  if (status.value !== 'running') return
  status.value = 'paused'
  cancelAnimationFrame(raf)
  raf = 0
  draw()
}

function resumeGame() {
  if (status.value !== 'paused') return
  status.value = 'running'
  lastTime = performance.now()
  cancelAnimationFrame(raf)
  raf = requestAnimationFrame(frame)
}

function togglePause() {
  if (status.value === 'running') pauseGame()
  else if (status.value === 'paused') resumeGame()
}

function endGame() {
  status.value = 'over'
  cancelAnimationFrame(raf)
  raf = 0
  if (score.value > localBest.value) {
    localBest.value = score.value
    localStorage.setItem(`classmemo.dino.best.${auth.user?.id || 'guest'}`, String(localBest.value))
  }
  draw()
  void submitScore()
}

// 速度只跟分数走：前 1000 分几乎不变，之后按节点匀速抬升，后段逐渐放缓。
function speedForScore(value) {
  const score0 = Math.max(0, value)
  for (let i = 1; i < SPEED_KNOTS.length; i += 1) {
    const [endScore, endMult] = SPEED_KNOTS[i]
    if (score0 <= endScore) {
      const [startScore, startMult] = SPEED_KNOTS[i - 1]
      const t = (score0 - startScore) / (endScore - startScore)
      return BASE_SPEED * (startMult + (endMult - startMult) * t)
    }
  }
  return MAX_SPEED
}

// 上分速率：1x = 1.00、5x = 2.00，中间按指数曲线（幂函数）平滑过渡。
// 指数取 ln2/ln5 ≈ 0.4307，保证 5x 时刚好是 1x 的两倍。
const SCORE_RATE_EXP = Math.log(2) / Math.log(5)
function scoreRateForSpeed(mult) {
  return Math.pow(Math.max(1, mult), SCORE_RATE_EXP)
}

// 0 = 开局，1 = 最高速。后段障碍密度、组合和间距都按这个值递进。
function difficulty() {
  return Math.min(1, Math.max(0, (speed.value - BASE_SPEED) / (MAX_SPEED - BASE_SPEED)))
}

function pushCactus(x, large) {
  const h = large ? 100 : 70
  obstacles.push({
    type: large ? 'cactus-large' : 'cactus-small',
    x,
    y: GROUND - h,
    w: large ? 50 : 34,
    h,
  })
  return large ? 50 : 34
}

// 连排仙人掌的数量由速度倍率决定：
//   1.00x ~ 1.69x → 1 株
//   1.70x ~ 2.29x → 最多 2 株
//   2.30x 以上    → 最多 3 株
// 概率随倍率平滑上升，避免刚到 1.7x 就密集刷双株。
function cactusGroupCount() {
  const mult = speed.value / BASE_SPEED
  if (mult < 1.7) return 1
  const p2 = Math.min(0.5, 0.16 + (mult - 1.7) * 0.3)
  if (Math.random() >= p2) return 1
  if (mult >= 2.3) {
    const p3 = Math.min(0.34, 0.06 + (mult - 2.3) * 0.26)
    if (Math.random() < p3) return 3
  }
  return 2
}

// 返回这一组障碍的横向总宽，用来给下一组留出落地时间。
function spawnObstacle() {
  const late = difficulty()
  // 原版翼龙 700 分后才出现；后段略提高概率，但不会变成全是鸟。
  if (score.value >= 700 && Math.random() < 0.18 + late * 0.12) {
    obstacles.push({
      type: 'bird',
      x: W + 60,
      y: GROUND - (Math.random() < 0.5 ? 100 : 68),
      w: 92,
      h: 80,
    })
    return 92
  }

  // 连排仙人掌严格按「当前速度倍率」解锁，而不是按分数：
  // 1.0x 阶段永远只有单株；1.7x 之后才可能出现双株；2.3x 之后才可能出现三株。
  // 这样低速时不会出现跨不过去的组合，连排只在真正有速度冗余时出现。
  const count = cactusGroupCount()

  const startX = W + 60
  let x = startX
  for (let i = 0; i < count; i += 1) {
    const large = Math.random() < 0.42
    const width = pushCactus(x, large)
    // 组内间距也随机：太整齐会被玩家背板，太密则可能无解，保持在 10~26px。
    x += width + 10 + Math.random() * 16
  }
  return x - startX
}

function collides(a, b) {
  const padX = b.type === 'bird' ? 18 : a.ducking ? 8 : 12
  const padY = b.type === 'bird' ? 14 : 6
  return a.x + padX < b.x + b.w - padX &&
    a.x + a.w - padX > b.x + padX &&
    a.y + padY < b.y + b.h - padY &&
    a.y + a.h - padY > b.y + padY
}

function frame(now) {
  if (status.value !== 'running') return
  const dt = Math.min(0.034, Math.max(0, (now - lastTime) / 1000))
  lastTime = now
  elapsed += dt
  // 上分速率只跟速度倍率有关：1x 为基准，5x 时正好 2 倍。
  // 基准 56.5 分/秒（480 ÷ 8.5）：9000 分约 1 分 50 秒，比旧版按距离算更快。
  scoreAcc += (BASE_SPEED / 8.5) * scoreRateForSpeed(speed.value / BASE_SPEED) * dt
  score.value = Math.floor(scoreAcc)
  // 速度按分数曲线平滑跟随；不再用固定加速度，避免开局几十秒就冲到高速。
  const targetSpeed = speedForScore(score.value)
  speed.value += (targetSpeed - speed.value) * Math.min(1, dt * 2.5)
  groundOffset = (groundOffset + speed.value * dt) % GROUND_PATTERN_W

  dino.vy += GRAVITY * dt
  dino.y += dino.vy * dt
  const floorY = GROUND - (dino.ducking ? DUCK_H : DINO_H)
  if (dino.y > floorY) {
    dino.y = floorY
    dino.vy = 0
  }
  // 按住下蹲期间，落地那一帧自动接上下蹲。
  if (duckHeld && !dino.ducking) setDuck(true)

  spawnTimer -= dt
  if (spawnTimer <= 0) {
    const groupWidth = spawnObstacle()
    // 反应窗口按「时间」给，不随速度压缩：速度越高障碍在屏幕上的间距越大，
    // 后段密度反而下降，避免高速时落地就要立刻再跳、根本没有喘息空间。
    const breath = 0.95 + Math.random() * 0.45
    const comboExtra = (groupWidth / speed.value) * 0.55
    spawnTimer = Math.max(0.68, breath * (1 - difficulty() * 0.06) + comboExtra)
  }
  for (const obstacle of obstacles) {
    obstacle.x -= (speed.value + (obstacle.type === 'bird' ? 55 : 0)) * dt
  }
  obstacles = obstacles.filter((obstacle) => obstacle.x + obstacle.w > -40)
  for (const cloud of clouds) cloud.x -= speed.value * 0.16 * dt
  clouds = clouds.filter((cloud) => cloud.x > -110)
  if (clouds.length < 3) clouds.push({ x: W + 100, y: 28 + Math.random() * 58 })

  const dinoBox = {
    x: dino.x,
    y: dino.ducking ? dino.y + DUCK_HIT_OFFSET_Y : dino.y,
    w: dino.ducking ? DUCK_W : DINO_W,
    h: dino.ducking ? DUCK_HIT_H : DINO_H,
    ducking: dino.ducking,
  }
  if (obstacles.some((obstacle) => collides(dinoBox, obstacle))) {
    endGame()
    return
  }
  draw()
  raf = requestAnimationFrame(frame)
}

function drawImage(sourceX, sourceY, sourceW, sourceH, x, y, w, h) {
  if (!sprite?.complete || !sprite.naturalWidth) return
  if (sourceX < 0 || sourceY < 0 || sourceW <= 0 || sourceH <= 0 ||
      sourceX + sourceW > sprite.naturalWidth || sourceY + sourceH > sprite.naturalHeight) return
  ctx.drawImage(
    sprite,
    sourceX, sourceY, sourceW, sourceH,
    Math.round(x), Math.round(y), Math.round(w), Math.round(h),
  )
}

// 精灵图各动作的原始横坐标（2x 图，单位：源像素；每帧 88px，从 1338 起连续排列）。
// 1338=待机（睁眼） 1426=待机（眨眼） 1514=奔跑（前腿抬起） 1602=奔跑（后腿抬起） 1690=撞死
const RUN_FRAMES = [1514, 1602]
const IDLE_FRAME = 1338
const DEAD_FRAME = 1690
const DUCK_FRAMES = [1874, 1992]

function drawDino() {
  let sourceX = IDLE_FRAME
  let sourceW = 88
  let width = DINO_W
  let height = DINO_H
  if (dino.ducking) {
    sourceX = DUCK_FRAMES[Math.floor(elapsed * 8) % DUCK_FRAMES.length]
    sourceW = 110
    width = DUCK_W
    height = DUCK_H
  } else if (status.value === 'over') {
    sourceX = DEAD_FRAME
  } else if (dino.y >= GROUND - DINO_H - 0.5) {
    sourceX = RUN_FRAMES[Math.floor(elapsed * 12) % RUN_FRAMES.length]
  }
  drawImage(sourceX, 2, sourceW, 94, dino.x, dino.y, width, height)
}

function drawObstacle(obstacle) {
  if (obstacle.type === 'bird') {
    const frameOffset = Math.floor(elapsed * 7) % 2
    drawImage(260 + frameOffset * 92, 2, 92, 80, obstacle.x, obstacle.y, obstacle.w, obstacle.h)
  } else if (obstacle.type === 'cactus-large') {
    drawImage(652, 2, 50, 100, obstacle.x, obstacle.y, obstacle.w, obstacle.h)
  } else {
    drawImage(446, 2, 34, 70, obstacle.x, obstacle.y, obstacle.w, obstacle.h)
  }
}

function draw() {
  if (!ctx) return
  ctx.clearRect(0, 0, W, H)
  for (const cloud of clouds) drawImage(166, 2, 92, 28, cloud.x, cloud.y, 110, 34)
  drawImage(2, 104, GROUND_PATTERN_W, 24, -groundOffset, GROUND, GROUND_PATTERN_W, 18)
  drawImage(2, 104, GROUND_PATTERN_W, 24, GROUND_PATTERN_W - groundOffset, GROUND, GROUND_PATTERN_W, 18)
  drawDino()
  for (const obstacle of obstacles) drawObstacle(obstacle)
}

const isWeChat = /MicroMessenger/i.test(navigator.userAgent)

function nativeFullscreenElement() {
  return document.fullscreenElement || document.webkitFullscreenElement || null
}

async function requestNativeFullscreen(element) {
  const request = element?.requestFullscreen || element?.webkitRequestFullscreen
  if (typeof request !== 'function') return false
  try {
    await request.call(element, { navigationUI: 'hide' })
    return true
  } catch {
    try {
      await request.call(element)
      return true
    } catch {
      return false
    }
  }
}

async function exitNativeFullscreen() {
  try {
    if (document.exitFullscreen) await document.exitFullscreen()
    else if (document.webkitExitFullscreen) await document.webkitExitFullscreen()
  } catch { /* 系统可能已经退出 */ }
}

function enterImmersive() {
  immersive.value = true
  isFullscreen.value = true
  document.body.classList.add('dino-immersive')
  // 微信 / Android WebView 大多不支持 Fullscreen API，页面内沉浸模式仍然能隐藏页面滚动，
  // 把游戏区铺满可视区域；横屏提示由 CSS 负责。
  if (coarsePointer.value && screen.orientation?.lock) {
    try { screen.orientation.lock('landscape') } catch { /* 浏览器不允许锁定，用户手动横屏 */ }
  }
}

function exitImmersive() {
  immersive.value = false
  isFullscreen.value = false
  document.body.classList.remove('dino-immersive')
  try { screen.orientation?.unlock?.() } catch { /* 忽略 */ }
}

async function toggleFullscreen() {
  if (nativeFullscreenElement() || immersive.value) {
    if (immersive.value) exitImmersive()
    else await exitNativeFullscreen()
    return
  }
  const element = gameCard.value
  const native = await requestNativeFullscreen(element)
  if (native) {
    isFullscreen.value = true
    if (coarsePointer.value && screen.orientation?.lock) {
      try { await screen.orientation.lock('landscape') } catch { /* 用户手动横屏 */ }
    }
    if (coarsePointer.value && window.matchMedia('(orientation: portrait)').matches) {
      pauseGame()
      resumeAfterRotate = true
      ui.toast('已进入全屏，请把手机横过来', 'info')
    }
    return
  }
  // 微信浏览器 / 部分 Android WebView 没有 Fullscreen API，或策略拒绝。
  // 这不是“权限错误”，直接用页面内沉浸模式适配，避免用户被提示卡死。
  enterImmersive()
  if (coarsePointer.value && window.matchMedia('(orientation: portrait)').matches) {
    pauseGame()
    resumeAfterRotate = true
    ui.toast(isWeChat ? '已进入沉浸模式，请把手机横过来' : '已进入沉浸模式，横屏体验更佳', 'info')
  }
}

function onFullscreenChange() {
  isFullscreen.value = !!nativeFullscreenElement() || immersive.value
  if (isFullscreen.value && coarsePointer.value && window.matchMedia('(orientation: portrait)').matches) {
    pauseGame()
    resumeAfterRotate = true
  }
}

function onOrientationChange() {
  if (!window.matchMedia('(orientation: landscape)').matches) return
  if (resumeAfterRotate && status.value === 'paused') resumeGame()
  resumeAfterRotate = false
}

function onKey(event) {
  if (['INPUT', 'TEXTAREA', 'SELECT'].includes(event.target?.tagName)) return
  if (['Space', 'ArrowUp', 'KeyW'].includes(event.code)) {
    event.preventDefault()
    if (!event.repeat) jump()
  } else if (event.code === 'ArrowDown') {
    event.preventDefault()
    if (!event.repeat) pressDuck()
  } else if (event.code === 'KeyF') {
    event.preventDefault()
    if (!event.repeat) void toggleFullscreen()
  } else if (['KeyP', 'Escape'].includes(event.code)) {
    event.preventDefault()
    if (event.code === 'Escape' && nativeFullscreenElement()) void exitNativeFullscreen()
    else if (event.code === 'Escape' && immersive.value) exitImmersive()
    else togglePause()
  }
}

function onKeyUp(event) {
  if (event.code === 'ArrowDown') releaseDuck()
}

function onVisibility() {
  if (document.visibilityState === 'hidden') pauseGame()
}

onMounted(() => {
  const canvasEl = canvas.value
  canvasEl.width = W * RENDER_SCALE
  canvasEl.height = H * RENDER_SCALE
  ctx = canvasEl.getContext('2d')
  ctx.setTransform(RENDER_SCALE, 0, 0, RENDER_SCALE, 0, 0)
  ctx.imageSmoothingEnabled = false
  coarsePointer.value = window.matchMedia('(pointer: coarse)').matches
  sprite = new Image()
  sprite.onload = draw
  sprite.onerror = () => ui.toast('游戏素材加载失败，请刷新重试', 'err')
  sprite.src = dinoSprite
  draw()
  window.addEventListener('keydown', onKey)
  window.addEventListener('keyup', onKeyUp)
  document.addEventListener('visibilitychange', onVisibility)
  document.addEventListener('fullscreenchange', onFullscreenChange)
  screen.orientation?.addEventListener('change', onOrientationChange)
  offOrientation = () => screen.orientation?.removeEventListener('change', onOrientationChange)
  offWs = onWs('dino-score', queueLeaderboardRefresh)
  offReconnect = onWsReconnect(loadLeaderboard)
  void loadLeaderboard()
})

onBeforeUnmount(() => {
  cancelAnimationFrame(raf)
  clearTimeout(wsTimer)
  window.removeEventListener('keydown', onKey)
  window.removeEventListener('keyup', onKeyUp)
  document.removeEventListener('visibilitychange', onVisibility)
  document.removeEventListener('fullscreenchange', onFullscreenChange)
  offOrientation?.()
  offWs?.()
  offReconnect?.()
  document.body.classList.remove('dino-immersive')
  if (nativeFullscreenElement() === gameCard.value) void exitNativeFullscreen()
})
</script>

<template>
  <div class="dino-page">
    <header class="dino-hero">
      <div>
        <h1>Entertainment <span>(beta)</span></h1>
        <p>Chromium 经典 Dino · 空格 / ↑ / 点击跳跃 · ↓ 下蹲 · 速度持续提升</p>
      </div>
      <div class="dino-best">个人最佳 <b>{{ Math.max(localBest, myBest) }}</b></div>
    </header>

    <section class="card total-card" aria-label="班级累计总分">
      <div class="total-label">
        <span>班级累计总分</span>
        <small>全班每一局分数都累加 · 点数字看完整值</small>
      </div>
      <button
        type="button"
        class="total-num"
        :title="showTotalFull ? '点击收起' : '点击查看完整数字'"
        :aria-label="`班级累计总分 ${totalScore} 分，点击切换缩写`"
        @click="showTotalFull = !showTotalFull"
      >{{ totalText }}</button>
    </section>

    <section class="card leaderboard" aria-labelledby="dino-leaderboard-title">
      <div class="leaderboard-head">
        <div>
          <h2 id="dino-leaderboard-title">排行榜</h2>
          <p class="muted">所有玩家最佳成绩</p>
        </div>
        <div class="leaderboard-tools">
          <span v-if="myRank" class="my-rank">我的排名 <b>#{{ myRank }}</b> · 最佳 <b>{{ myBest }}</b></span>
          <button class="btn ghost sm" :disabled="loading" @click="loadLeaderboard">{{ loading ? '刷新中…' : '刷新' }}</button>
        </div>
      </div>
      <div v-if="loadError" class="msg err">{{ loadError }}</div>
      <div v-else-if="loading && !rows.length" class="muted empty">正在加载排行榜…</div>
      <div v-else-if="!rows.length" class="muted empty">还没有成绩，来跑第一局吧。</div>
      <template v-else>
        <div class="podium">
          <div v-for="row in topRows" :key="row.id" class="podium-card" :class="['place-' + row.rank, { me: row.id === auth.user?.id }]">
            <span class="podium-rank">#{{ row.rank }}</span>
            <strong>{{ row.name }}<span v-if="row.id === auth.user?.id" class="me-tag">我</span></strong>
            <b>{{ row.score }}</b>
          </div>
        </div>
        <div v-if="restRows.length" class="expand-wrap">
          <button class="btn ghost" :aria-expanded="showAll" @click="showAll = !showAll">
            {{ showAll ? '收起完整排行榜' : `展开完整排行榜（其余 ${restRows.length} 人）` }}
          </button>
        </div>
        <div v-if="showAll && restRows.length" class="table-wrap">
          <table class="rank-table">
            <thead><tr><th>排名</th><th>玩家</th><th>分数</th></tr></thead>
            <tbody>
              <tr v-for="row in restRows" :key="row.id" :class="{ me: row.id === auth.user?.id }">
                <td><span class="rank">#{{ row.rank }}</span></td>
                <td>{{ row.name }}<span v-if="row.id === auth.user?.id" class="me-tag">我</span></td>
                <td><b>{{ row.score }}</b></td>
              </tr>
            </tbody>
          </table>
        </div>
      </template>
      <p v-if="submitting" class="muted submit-tip">正在提交成绩…</p>
    </section>

    <div v-if="coarsePointer" class="mobile-tip">
      <span>手机建议横屏并开启全屏，画面更清楚。</span>
      <button class="btn ghost sm" @click="toggleFullscreen">全屏游戏</button>
    </div>

    <section ref="gameCard" class="card game-card" :class="{ immersive }" aria-label="Dino 游戏区" @contextmenu.prevent>
      <div class="game-hud">
        <span>SCORE <b>{{ String(score).padStart(5, '0') }}</b></span>
        <span>BEST <b>{{ String(Math.max(localBest, myBest)).padStart(5, '0') }}</b></span>
        <span>{{ speedText }}</span>
        <button class="btn ghost sm fullscreen-btn" @click="toggleFullscreen">{{ isFullscreen ? '退出全屏' : '全屏' }}</button>
      </div>
      <div class="game-stage" @pointerdown.left.prevent="stagePointerDown">
        <canvas ref="canvas" class="game-canvas" aria-label="Chromium Dino 跑酷游戏画面"></canvas>
        <div v-if="status !== 'running'" class="game-overlay">
          <strong>{{ statusText }}</strong>
          <button v-if="status === 'ready'" class="btn primary" @pointerdown.stop @click="startGame">开始游戏</button>
          <button v-else-if="status === 'paused'" class="btn primary" @pointerdown.stop @click="resumeGame">继续</button>
          <template v-else>
            <span>本局得分 {{ score }}</span>
            <button v-if="submitFailed" class="btn ghost" @pointerdown.stop @click="submitScore">重提成绩</button>
            <button class="btn primary" @pointerdown.stop @click="startGame">再来一局</button>
          </template>
        </div>
        <div v-if="isFullscreen && coarsePointer" class="rotate-hint">
          <strong>请把手机横过来</strong>
          <span>横屏后自动继续游戏</span>
        </div>
      </div>
      <div class="game-actions">
        <button class="btn ghost" :disabled="status === 'ready' || status === 'over'" @click="togglePause">
          {{ status === 'paused' ? '继续' : '暂停' }}
        </button>
        <button class="btn ghost" @click="jump">跳跃</button>
        <button
          class="btn ghost duck-btn"
          :disabled="status !== 'running'"
          @pointerdown.prevent="pressDuck"
          @pointerup.prevent="releaseDuck"
          @pointercancel.prevent="releaseDuck"
          @dragstart.prevent
        >下蹲（按住）</button>
        <span class="muted">{{ statusText }}</span>
      </div>
    </section>
  </div>
</template>

<style scoped>
.dino-page { width: 100%; max-width: 1440px; margin: 0 auto; }
.dino-hero { display: flex; align-items: flex-end; justify-content: space-between; gap: 16px; margin-bottom: 16px; }
.dino-hero h1 { margin: 0; font-size: 26px; }
.dino-hero h1 span { font-size: 15px; color: var(--text-dim); font-weight: 500; }
.dino-hero p { margin: 6px 0 0; color: var(--text-dim); font-size: 13px; }
.dino-best { padding: 8px 12px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); font-size: 13px; white-space: nowrap; }
.dino-best b { color: var(--accent-strong); font-size: 18px; margin-left: 4px; }
.total-card {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 16px;
  padding: 14px 18px;
  background: color-mix(in srgb, var(--accent) 6%, var(--panel));
}
.total-label span { display: block; font-size: 13px; color: var(--text-dim); }
.total-label small { display: block; margin-top: 2px; font-size: 12px; color: var(--text-dim); opacity: .75; }
.total-num {
  border: 0;
  background: none;
  padding: 0 4px;
  font: 800 clamp(26px, 5vw, 38px)/1.05 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  color: var(--accent-strong);
  cursor: pointer;
  letter-spacing: -.02em;
  white-space: nowrap;
}
.total-num:active { opacity: .65; }
.total-num:focus-visible { outline: 2px solid var(--accent); outline-offset: 4px; border-radius: 6px; }
.card { border-radius: 16px; padding: 16px; min-width: 0; }
.leaderboard { margin-bottom: 16px; }
.leaderboard h2 { margin: 0; font-size: 18px; }
.leaderboard-head { display: flex; align-items: center; justify-content: space-between; gap: 12px; }
.leaderboard-head p { margin: 3px 0 0; }
.leaderboard-tools { display: flex; align-items: center; justify-content: flex-end; gap: 10px; flex-wrap: wrap; }
.my-rank { padding: 7px 10px; border-radius: 9px; background: color-mix(in srgb, var(--accent) 10%, transparent); font-size: 13px; white-space: nowrap; }
.my-rank b { color: var(--accent-strong); }
.podium { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; margin-top: 14px; }
.podium-card { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: 10px; min-width: 0; padding: 12px 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--panel); }
.podium-card.place-1 { border-color: color-mix(in srgb, #d9a520 55%, var(--line)); }
.podium-card.place-2 { border-color: color-mix(in srgb, #8a96a3 55%, var(--line)); }
.podium-card.place-3 { border-color: color-mix(in srgb, #b9784a 55%, var(--line)); }
.podium-card.me { background: color-mix(in srgb, var(--accent) 9%, var(--panel)); }
.podium-rank { color: var(--text-dim); font: 700 13px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
.podium-card strong { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 14px; }
.podium-card > b { color: var(--accent-strong); font: 700 18px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
.me-tag { margin-left: 5px; color: var(--accent-strong); font-size: 11px; }
.expand-wrap { display: flex; justify-content: center; margin-top: 12px; }
.table-wrap { max-height: 360px; overflow: auto; margin-top: 12px; border: 1px solid var(--line); border-radius: 10px; }
.rank-table { width: 100%; border-collapse: collapse; font-size: 13px; }
.rank-table th, .rank-table td { padding: 8px 10px; border-bottom: 1px solid var(--line); text-align: left; }
.rank-table th:last-child, .rank-table td:last-child { text-align: right; }
.rank-table tr.me { background: color-mix(in srgb, var(--accent) 9%, transparent); }
.rank { display: inline-block; min-width: 28px; text-align: center; }
.empty { padding: 30px 8px; text-align: center; }
.submit-tip { margin: 10px 0 0; text-align: center; }
.mobile-tip { display: flex; align-items: center; justify-content: space-between; gap: 12px; margin-bottom: 10px; padding: 10px 12px; border: 1px solid var(--line); border-radius: 10px; background: var(--panel); color: var(--text-dim); font-size: 13px; }
.game-card { width: 100%; }
.game-hud { display: flex; align-items: center; gap: 16px; font: 12px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; color: var(--text-dim); margin-bottom: 10px; }
.game-hud b { color: var(--text); font-size: 16px; margin-left: 4px; }
.fullscreen-btn { margin-left: auto; font-family: inherit; }
.game-stage { position: relative; width: 100%; border: 1px solid var(--line); border-radius: 12px; overflow: hidden; background: #f7f7f7; touch-action: none; user-select: none; cursor: pointer; }
/* 移动端触控：长按不选中按钮文字、不弹系统菜单、不出现蓝色高亮或焦点框 */
.game-card,
.game-card * {
  -webkit-user-select: none;
  user-select: none;
  -webkit-touch-callout: none;
  -webkit-tap-highlight-color: transparent;
}
.game-card button,
.game-card .game-stage,
.game-card canvas {
  outline: none !important;
  touch-action: none;
}
.game-card button:focus,
.game-card button:focus-visible,
.game-card canvas:focus {
  outline: none !important;
}
.game-canvas { display: block; width: 100%; height: auto; aspect-ratio: 4 / 1; image-rendering: pixelated; }
.game-overlay { position: absolute; inset: 0; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 10px; background: rgba(247,247,247,.78); text-align: center; padding: 16px; }
.game-overlay strong { font-size: 15px; }
.game-overlay span { color: var(--text-dim); font-size: 13px; }
.game-actions { display: flex; align-items: center; gap: 8px; margin-top: 12px; flex-wrap: wrap; }
/* 触屏上加大下蹲/跳跃按钮的命中区域，避免贴边或被浏览器底部手势区吃掉第一下 */
@media (pointer: coarse) {
  .game-actions { padding-bottom: env(safe-area-inset-bottom, 0px); }
  .game-actions .btn { min-height: 46px; padding: 10px 18px; font-size: 14.5px; }
  .duck-btn { min-width: 116px; }
}
.game-actions .muted { margin-left: auto; font-size: 12px; }
.rotate-hint { display: none; }
.game-card:fullscreen { width: 100vw; height: 100vh; display: flex; flex-direction: column; justify-content: center; padding: clamp(12px, 3vw, 36px); border-radius: 0; background: var(--bg, #f7f7f7); }
.game-card:fullscreen .game-stage { max-height: calc(100vh - 120px); }
.game-card:fullscreen .game-canvas { max-height: calc(100vh - 140px); object-fit: contain; }
/* 微信 / Android WebView 没有 Fullscreen API 时的页面内沉浸模式 */
.game-card.immersive {
  position: fixed;
  inset: 0;
  z-index: 9999;
  width: 100vw;
  height: 100vh;
  height: 100dvh;
  display: flex;
  flex-direction: column;
  justify-content: center;
  padding: max(10px, env(safe-area-inset-top)) max(12px, env(safe-area-inset-right))
    max(10px, env(safe-area-inset-bottom)) max(12px, env(safe-area-inset-left));
  border: 0;
  border-radius: 0;
  overflow: hidden;
  background: var(--bg, #f7f7f7);
}
.game-card.immersive .game-hud { flex: none; }
.game-card.immersive .game-stage {
  flex: 1;
  min-height: 0;
  display: flex;
  align-items: center;
  max-height: none;
}
.game-card.immersive .game-canvas {
  width: 100%;
  max-height: 100%;
  object-fit: contain;
}
.game-card.immersive .game-actions { flex: none; }
:global(body.dino-immersive) { overflow: hidden; }
@media (orientation: portrait) and (pointer: coarse) {
  .game-card:fullscreen .rotate-hint,
  .game-card.immersive .rotate-hint { position: absolute; inset: 0; z-index: 3; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; background: rgba(247,247,247,.94); color: #1f2733; text-align: center; }
  .rotate-hint strong { font-size: 22px; }
  .rotate-hint span { color: #64748b; font-size: 14px; }
}
@media (max-width: 720px) {
  .dino-hero { align-items: flex-start; flex-direction: column; }
  .total-card { align-items: flex-start; flex-direction: column; gap: 4px; }
  .leaderboard-head { align-items: flex-start; flex-direction: column; }
  .leaderboard-tools { width: 100%; justify-content: space-between; }
  .podium { grid-template-columns: 1fr; }
  .podium-card { padding: 10px 12px; }
  .game-hud { gap: 8px; flex-wrap: wrap; }
  .game-hud b { font-size: 14px; }
  .game-actions .muted { width: 100%; margin-left: 0; }
}
</style>
