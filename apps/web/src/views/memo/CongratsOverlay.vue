<script>
// 判定逻辑与礼炮动画放在模块级：组件里用得上，单元测试也能直接验证（不用渲染组件）。

/** 真实日历日期（本地时区）—— 用来判「是不是今天」。
 *  /api/today 有学校口径（8 点前算前一天），不能拿来判「是不是今天」：
 *  否则 7:50 打开时会把昨天当成今天，昨天全勾完就误弹「今日作业完成」。 */
export function calendarTodayYmd(d = new Date()) {
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
}

/**
 * 「当天作业是不是全做完了」。
 * lines 可能是行数组，也可能是行数（老调用方）；数组直接 Number() 会得到 NaN，
 * 结果每科都被判成「没有作业」→ 永远不弹，所以必须按数组长度取。
 */
export function isAllHomeworkDone(subjState) {
  const subs = Object.keys(subjState || {})
  if (!subs.length) return false
  return subs.every((s) => {
    const x = subjState[s] || {}
    const lines = Array.isArray(x.lines) ? x.lines.length : Number(x.lines) || 0
    if (lines <= 0) return false
    const marked = new Set((x.items || []).map(Number))
    // 一个逐项下标都没有：早期客户端只存整科标记，只能信它
    if (!marked.size) return !!x.done
    for (let i = 0; i < lines; i++) if (!marked.has(i)) return false
    return true
  })
}

/**
 * 该不该弹恭喜弹窗。
 *  · date 是真实日历上的今天（/api/today 的口径不算数）
 *  · 翻历史不弹（date 与 todayDate 对不上）
 *  · 当天作业全完成才弹
 * 父组件没给 date 时，按「父组件已经判定过」处理（直接显示）。
 */
export function shouldCelebrate({ date, todayDate, subjState }) {
  if (!date) return true
  if (date !== calendarTodayYmd()) return false
  if (todayDate && date !== todayDate) return false
  const subs = Object.keys(subjState || {})
  if (!subs.length) return true
  return isAllHomeworkDone(subjState)
}

const CONFETTI_COLORS = [
  '#e74c5e',
  '#2bb673',
  '#4f7cff',
  '#f5a623',
  '#9b59f6',
  '#ff8fb1',
  '#ffd166',
  '#42d4f4',
  '#ff7a45',
]

// 礼炮最长跑多久（毫秒）：约 6 秒自停，和旧版一致。
const MAX_MS = 6500

/**
 * canvas 礼炮：两侧斜射 + 顶部雨 + 中间升空炸开。
 * 返回停止函数（组件卸载时调用）。
 */
export function startConfetti(canvas) {
  if (!canvas || !canvas.getContext) return () => {}
  // 用户在系统里关了动画效果：直接不演，别硬来
  if (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches) return () => {}
  const ctx = canvas.getContext('2d')
  if (!ctx) return () => {}

  const dpr = Math.min(window.devicePixelRatio || 1, 2)
  const rand = (min, max) => min + Math.random() * (max - min)
  const pickColor = () => CONFETTI_COLORS[Math.floor(Math.random() * CONFETTI_COLORS.length)]

  let W = 0
  let H = 0
  let stopped = false

  function resize() {
    W = canvas.clientWidth || window.innerWidth
    H = canvas.clientHeight || window.innerHeight
    canvas.width = Math.round(W * dpr)
    canvas.height = Math.round(H * dpr)
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  }
  resize()
  window.addEventListener('resize', resize)

  const flakes = [] // 纸屑
  const rockets = [] // 升空的礼花弹
  const sparks = [] // 爆炸碎片
  const rings = [] // 爆炸光晕

  function makeFlake(x, y, vx, vy, life, drag) {
    return {
      x,
      y,
      vx,
      vy,
      drag: drag || 0.915,
      w: rand(4.5, 8),
      h: rand(9, 16),
      color: pickColor(),
      alpha: rand(0.88, 1),
      rot: rand(0, Math.PI * 2),
      vr: rand(-0.14, 0.14),
      spin: rand(0, Math.PI * 2),
      vs: rand(0.06, 0.2),
      sway: rand(0.6, 1.9),
      phase: rand(0, Math.PI * 2),
      age: 0,
      life,
      shape: Math.random() < 0.18 ? 'ribbon' : Math.random() < 0.22 ? 'dot' : 'rect',
    }
  }

  function burst(x, y, count, angle) {
    for (let i = 0; i < count; i++) {
      const a = angle + rand(-0.42, 0.42)
      const speed = rand(15, 24)
      flakes.push(makeFlake(x, y, Math.cos(a) * speed, Math.sin(a) * speed, rand(4.4, 6.4)))
    }
  }

  function rain(count) {
    for (let i = 0; i < count; i++) {
      flakes.push(makeFlake(rand(-30, W + 30), rand(-70, -12), rand(-0.8, 0.8), rand(1.4, 3.2), rand(4.4, 5.2), 0.935))
    }
  }

  function launchRocket() {
    rockets.push({
      x: rand(W * 0.12, W * 0.88),
      y: H + 8,
      vx: rand(-0.7, 0.7),
      vy: rand(-17.5, -14),
      color: pickColor(),
      trail: [],
      age: 0,
    })
  }

  function explode(x, y, color) {
    rings.push({ x, y, r0: rand(14, 24), color, age: 0, life: 0.24 })
    const n = 80 + Math.floor(Math.random() * 40)
    for (let i = 0; i < n; i++) {
      const a = (i / n) * Math.PI * 2 + rand(-0.07, 0.07)
      const speed = rand(2.2, 7.8) * (Math.random() < 0.22 ? 0.5 : 1)
      sparks.push({
        x,
        y,
        px: x,
        py: y,
        vx: Math.cos(a) * speed,
        vy: Math.sin(a) * speed,
        color: Math.random() < 0.28 ? '#fff6cf' : color,
        size: rand(1.1, 2.4),
        age: 0,
        life: rand(0.9, 1.8),
      })
    }
  }

  // 起手：两侧斜射 + 顶部雨 + 四发升空弹
  const timers = []
  const later = (fn, ms) => timers.push(setTimeout(fn, ms))
  burst(W * 0.04, H * 0.95, 85, -Math.PI / 2.5)
  later(() => {
    if (!stopped) burst(W * 0.96, H * 0.95, 85, -Math.PI + Math.PI / 2.5)
  }, 150)
  for (let i = 0; i < 7; i++) {
    later(() => {
      if (!stopped) rain(11)
    }, 240 + i * 260)
  }
  ;[450, 1250, 2050, 2950].forEach((ms) => {
    later(() => {
      if (!stopped) launchRocket()
    }, ms)
  })
  // 兜底：不管粒子剩多少，最多跑 MAX_MS 就自己停
  timers.push(setTimeout(() => {
    stopped = true
    ctx.clearRect(0, 0, W, H)
  }, MAX_MS))

  let last = 0
  let prev = 0

  function frame(now) {
    if (stopped) return
    if (!last) {
      last = now
      prev = now
    }
    const dt = Math.min((now - prev) / 16.667, 2.2)
    prev = now
    ctx.clearRect(0, 0, W, H)

    // 纸屑
    for (let i = flakes.length - 1; i >= 0; i--) {
      const f = flakes[i]
      f.age += dt / 60
      f.vy += 0.26 * dt
      f.vx *= Math.pow(0.972, dt)
      f.vy *= Math.pow(f.vy < 0 ? 0.962 : f.drag, dt)
      f.x += (f.vx + Math.sin(f.age * 4.6 + f.phase) * f.sway) * dt
      f.y += f.vy * dt
      f.rot += f.vr * dt
      f.spin += f.vs * dt
      if (f.y > H + 40 || f.age > f.life) {
        flakes.splice(i, 1)
        continue
      }
      const alpha = Math.min(1, (f.life - f.age) / 0.6) * f.alpha
      ctx.save()
      ctx.globalAlpha = alpha
      ctx.translate(f.x, f.y)
      ctx.rotate(f.rot)
      ctx.fillStyle = f.color
      if (f.shape === 'dot') {
        ctx.beginPath()
        ctx.arc(0, 0, f.w * 0.42, 0, Math.PI * 2)
        ctx.fill()
      } else if (f.shape === 'ribbon') {
        ctx.strokeStyle = f.color
        ctx.lineWidth = 2.6
        ctx.lineCap = 'round'
        ctx.beginPath()
        ctx.moveTo(-f.w, 0)
        ctx.quadraticCurveTo(0, f.h * 0.5 * Math.cos(f.spin), f.w, 0)
        ctx.stroke()
      } else {
        const h = Math.max(1.5, f.h * Math.abs(Math.cos(f.spin)))
        ctx.fillRect(-f.w / 2, -h / 2, f.w, h)
      }
      ctx.restore()
    }

    // 升空的礼花弹（带尾迹）
    for (let i = rockets.length - 1; i >= 0; i--) {
      const r = rockets[i]
      r.age += dt / 60
      r.vy += 0.26 * dt
      r.x += r.vx * dt
      r.y += r.vy * dt
      r.trail.push({ x: r.x, y: r.y })
      if (r.trail.length > 9) r.trail.shift()
      ctx.save()
      for (let k = 0; k < r.trail.length; k++) {
        const p = r.trail[k]
        ctx.globalAlpha = 0.1 + 0.5 * (k / r.trail.length)
        ctx.fillStyle = k === r.trail.length - 1 ? '#fffbe8' : r.color
        ctx.beginPath()
        ctx.arc(p.x, p.y, 1 + 1.6 * (k / r.trail.length), 0, Math.PI * 2)
        ctx.fill()
      }
      ctx.restore()
      if (r.vy >= -2.2 || r.age > 1.2) {
        explode(r.x, r.y, r.color)
        rockets.splice(i, 1)
      }
    }

    // 爆炸光晕
    for (let i = rings.length - 1; i >= 0; i--) {
      const g = rings[i]
      g.age += dt / 60
      if (g.age > g.life) {
        rings.splice(i, 1)
        continue
      }
      const t = g.age / g.life
      ctx.save()
      ctx.globalAlpha = 0.5 * (1 - t)
      ctx.fillStyle = g.color
      ctx.beginPath()
      ctx.arc(g.x, g.y, g.r0 * (0.6 + 1.6 * t), 0, Math.PI * 2)
      ctx.fill()
      ctx.globalAlpha = 0.75 * (1 - t)
      ctx.fillStyle = '#fff8e0'
      ctx.beginPath()
      ctx.arc(g.x, g.y, g.r0 * 0.45 * (1 - t * 0.5), 0, Math.PI * 2)
      ctx.fill()
      ctx.restore()
    }

    // 爆炸碎片
    for (let i = sparks.length - 1; i >= 0; i--) {
      const s = sparks[i]
      s.age += dt / 60
      s.px = s.x
      s.py = s.y
      s.vy += 0.075 * dt
      s.vx *= Math.pow(0.965, dt)
      s.vy *= Math.pow(0.975, dt)
      s.x += s.vx * dt
      s.y += s.vy * dt
      if (s.age > s.life || s.y > H + 30) {
        sparks.splice(i, 1)
        continue
      }
      const a = Math.max(0, 1 - s.age / s.life)
      ctx.save()
      ctx.lineCap = 'round'
      ctx.beginPath()
      ctx.moveTo(s.px, s.py)
      ctx.lineTo(s.x, s.y)
      ctx.globalAlpha = a * 0.25
      ctx.strokeStyle = s.color
      ctx.lineWidth = s.size * 3.2
      ctx.stroke()
      ctx.globalAlpha = a
      ctx.strokeStyle = Math.random() < 0.5 ? '#fffdf2' : s.color
      ctx.lineWidth = s.size
      ctx.stroke()
      ctx.restore()
    }

    // 全撒完了就收工（约 6 秒）
    if (!flakes.length && !rockets.length && !sparks.length && !rings.length) {
      ctx.clearRect(0, 0, W, H)
      return
    }
    requestAnimationFrame(frame)
  }
  requestAnimationFrame(frame)

  return () => {
    stopped = true
    timers.forEach(clearTimeout)
    window.removeEventListener('resize', resize)
    ctx.clearRect(0, 0, W, H)
  }
}
</script>

<script setup>
// 「全部完成」恭喜弹窗：canvas 礼炮 + 约 6 秒自停。
// 长作业不参与「今天做完没做完」的判定（可能还有两周才到期），
// 只在弹窗里提醒一句。
import { ref, computed, onMounted, onBeforeUnmount, watch, nextTick } from 'vue'
import { subjectIcon } from './subjects'

const props = defineProps({
  pendingLong: { type: Array, default: () => [] }, // 还没做完的长作业
  date: { type: String, default: '' }, // 当前显示的日期（给了就自己再判一次该不该弹）
  todayDate: { type: String, default: '' }, // /api/today 的生效日期
  subjState: { type: Object, default: () => ({}) }, // { 学科: { lines, done, items } }
})
const emit = defineEmits(['close'])

const canvasEl = ref(null)
let stopConfetti = null

const show = computed(() =>
  shouldCelebrate({ date: props.date, todayDate: props.todayDate, subjState: props.subjState }),
)

/** 长作业提醒：最多列 3 个学科 */
const longHint = computed(() => {
  const list = Array.isArray(props.pendingLong) ? props.pendingLong : []
  if (!list.length) return ''
  const names = list
    .slice(0, 3)
    .map((h) => subjectIcon(h.subject || ''))
    .filter(Boolean)
    .join('、')
  return `📌 别忘啦：还有 <b>${list.length}</b> 项长作业没做完（${names}${list.length > 3 ? ' 等' : ''}）`
})

function close() {
  emit('close')
}
function onKey(e) {
  if (e.key === 'Escape') close()
}

function start() {
  if (stopConfetti || !show.value) return
  stopConfetti = startConfetti(canvasEl.value)
}
function stop() {
  if (!stopConfetti) return
  stopConfetti()
  stopConfetti = null
}

onMounted(() => {
  document.addEventListener('keydown', onKey)
  start()
})
onBeforeUnmount(() => {
  document.removeEventListener('keydown', onKey)
  stop()
})
watch(show, (v) => {
  if (v) nextTick(start)
  else stop()
})
</script>

<template>
  <div v-if="show" class="wrap" @mousedown.self="close">
    <canvas ref="canvasEl" class="canvas"></canvas>
    <div class="card" role="dialog" aria-modal="true">
      <div class="emoji">🎉</div>
      <div class="title">今天的作业全部完成！</div>
      <div class="sub">全部打勾，收工愉快 👏</div>
      <div v-if="longHint" class="long-hint" v-html="longHint"></div>
      <button class="btn primary ok-btn" @click="close">好的，知道啦</button>
    </div>
  </div>
</template>

<style scoped>
.wrap {
  position: fixed;
  inset: 0;
  z-index: 500;
  padding: 20px;
  display: flex;
  align-items: center;
  justify-content: center;
  background: rgb(10 14 26 / 42%);
  backdrop-filter: blur(5px);
  animation: fade 0.22s ease both;
}

.canvas {
  position: fixed;
  inset: 0;
  width: 100%;
  height: 100%;
  pointer-events: none;
}

.card {
  position: relative;
  z-index: 1;
  width: min(400px, 100%);
  text-align: center;
  background: var(--panel-solid);
  border: 1px solid var(--line);
  border-radius: 22px;
  padding: 30px 26px 22px;
  box-shadow: var(--shadow-lg);
  animation: pop 0.42s cubic-bezier(0.2, 0.9, 0.3, 1.3) both;
}

.emoji {
  font-size: 46px;
  line-height: 1.1;
  animation: bounce 1.1s ease-in-out infinite;
}

.title {
  font-size: 21px;
  font-weight: 800;
  margin: 8px 0 6px;
}

.sub {
  font-size: 13.5px;
  color: var(--text-dim);
  line-height: 1.7;
  margin-bottom: 10px;
}

.long-hint {
  font-size: 12.5px;
  line-height: 1.6;
  color: var(--warn);
  text-align: left;
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: 10px;
  padding: 9px 12px;
  margin: 0 0 16px;
}

.ok-btn {
  width: 100%;
  padding: 11px;
  font-size: 15px;
}

@keyframes fade {
  from {
    opacity: 0;
  }

  to {
    opacity: 1;
  }
}

@keyframes pop {
  from {
    transform: scale(0.72) translateY(18px);
    opacity: 0;
  }

  to {
    transform: none;
    opacity: 1;
  }
}

@keyframes bounce {
  0%,
  100% {
    transform: translateY(0);
  }

  50% {
    transform: translateY(-7px);
  }
}

@media (prefers-reduced-motion: reduce) {
  .card,
  .emoji,
  .wrap {
    animation: none;
  }
}
</style>
