<script setup>
// 备忘录页（全站核心）：日期导航 / 打勾完成 / 学科卡片 / 详情模态 / 长作业 /
// 默认显示管理（override）/ 离线补传 / WS 更新横幅 / 全部完成恭喜弹窗。
// 功能口径以 docs/frontend-inventory.md §3.3 为准，细节对齐旧版 app.js。
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { api } from '../api/client'
import { useAuthStore } from '../stores/auth'
import { useUiStore } from '../stores/ui'
import { onWs, onWsReconnect } from '../ws'
import { memoTextLines } from '../utils/richtext'
import { subjectIcon, fmtCnDate, shiftDateStr } from './memo/subjects'
import { stripPreview } from './memo/richtext-utils'
import { createDoneStore } from './memo/done'
import SubjectModal from './memo/SubjectModal.vue'
import OverridePanel from './memo/OverridePanel.vue'
import LongHwPanel from './memo/LongHwPanel.vue'
import CongratsOverlay from './memo/CongratsOverlay.vue'

const route = useRoute()
const router = useRouter()
const auth = useAuthStore()
const ui = useUiStore()

/* ---------- 状态 ---------- */
const loading = ref(true)
const todayDate = ref('') // /api/today 的生效日期（8 点前是昨天，可能被 override 覆盖）
const memoData = ref(null) // GET /api/memo 响应
const longHws = ref([])
const longHwsLoaded = ref(false) // 拉不到时不能拿空列表当「都完成了」
const banner = ref('') // WS memo-update 更新横幅
const modalSubject = ref('')
const ovOpen = ref(false)
const lhPanel = ref({ open: false, subject: '' })
const congratsPending = ref(null) // null=不弹；数组=待做长作业
let celebrated = false // 本次浏览只弹一次（内存态，重进页面会重置）

// 打勾体系（localStorage + 服务端双写 + 离线待补传队列）
const doneStore = createDoneStore({
  getUsername: () => auth.user?.username,
  toast: (t, k) => ui.toast(t, k),
})
const pendingCount = doneStore.pendingCount // 顶层解包给模板用

const currentDate = computed(() => memoData.value?.date || '')
const subjects = computed(() => memoData.value?.subjects || [])
const memos = computed(() => memoData.value?.memos || {})
const isAdmin = computed(() => auth.isAdmin)
const isSuper = computed(() => auth.isSuper)

// 问候语（按时段）
const greeting = (() => {
  const h = new Date().getHours()
  return h < 6 ? '夜深了' : h < 12 ? '早上好' : h < 14 ? '中午好' : h < 18 ? '下午好' : '晚上好'
})()

const dateLabel = computed(() => fmtCnDate(currentDate.value))

/* ---------- 卡片预览（60 字截断保留颜色，memoData 变化时重算一次） ---------- */
const previews = computed(() => {
  const m = {}
  subjects.value.forEach((s) => {
    m[s] = stripPreview(memos.value[s]?.content || '')
  })
  return m
})

function linesOf(s) {
  return memoTextLines(memos.value[s]?.content || '')
}

/* ---------- 长作业在卡片上的直接展示 ----------
 * 以前卡片只显示 📌N 个徽标，内容要点进详情才能看到；
 * 现在正文直接铺在卡片上，注明是长作业，截止时间一并展示。 */
function lhsOf(s) {
  return longHws.value.filter((h) => h.subject === s)
}
function dueText(due) {
  if (!due) return '无截止时间'
  const d = new Date(due + 'T00:00:00')
  if (Number.isNaN(d.getTime())) return `截止 ${due}`
  const today = new Date()
  today.setHours(0, 0, 0, 0)
  const days = Math.round((d.getTime() - today.getTime()) / 86400000)
  if (days === 0) return '今天截止'
  if (days > 0) return `剩 ${days} 天`
  return `已过期 ${-days} 天`
}

/* ---------- 打勾：整科 <-> 逐项 双向同步 ---------- */
/* 某科是否真的做完：以「当前作业行数」为准，逐行核对已勾下标。
 * 不能只看整科标记 —— 那是历史某刻算出来的快照，老师后来加了作业它不会自动失效，
 * 就会出现「没做完也弹恭喜」。整科打勾本身会把每一项都写进 done，所以核对下标不会误判。 */
function subjectAllMarked(date, s, lines) {
  if (!lines) return false
  const marked = new Set(doneStore.checkedItemIndexes(date, s))
  if (!marked.size) {
    // 老数据里可能只存了「整科已勾」而没有逐项下标（早期客户端只发 done），
    // 这种无下标可核对的情况只能信整科标记，否则会把已完成的科目显示成未完成。
    return !!doneStore.done[`${date}/${s}`]
  }
  for (let i = 0; i < lines; i++) if (!marked.has(i)) return false
  return true
}
function isSubjectDone(s) {
  const lines = linesOf(s).length
  if (!lines) return false
  return subjectAllMarked(currentDate.value, s, lines)
}

// 学科整体勾选状态：所有项都完成 = 该科完成（保存/恢复历史后按新内容重算）
function syncSubject(subject) {
  const cur = currentDate.value
  const lines = linesOf(subject)
  const allDone = lines.length > 0 && lines.every((_, i) => !!doneStore.done[`${cur}/${subject}/${i}`])
  const key = `${cur}/${subject}`
  if (allDone) doneStore.done[key] = true
  else delete doneStore.done[key]
  doneStore.saveDone()
  doneStore.markSubjectPending(cur, subject)
  doneStore.queueFlush(cur)
}

// 卡片整体打勾：等效于把该科所有作业项一次性勾上/取消；先改本地让界面立刻响应
function toggleSubjectDone(s) {
  const lines = linesOf(s)
  if (!lines.length) {
    ui.toast('该学科今天没有作业，无需勾选')
    return
  }
  const cur = currentDate.value
  const key = `${cur}/${s}`
  const nowDone = !isSubjectDone(s)
  for (const i of doneStore.checkedItemIndexes(cur, s)) delete doneStore.done[`${key}/${i}`]
  lines.forEach((_, i) => {
    const k = `${cur}/${s}/${i}`
    if (nowDone) doneStore.done[k] = true
    else delete doneStore.done[k]
  })
  if (nowDone) doneStore.done[key] = true
  else delete doneStore.done[key]
  doneStore.saveDone()
  doneStore.markSubjectPending(cur, s)
  doneStore.queueFlush(cur)
  ui.toast(nowDone ? `「${s}」已完成 🎉` : `已取消「${s}」完成`, nowDone ? 'ok' : 'info')
  maybeCelebrate()
}

/* ---------- 完成进度 pill：分母只统计「有作业」的学科 ---------- */
const progress = computed(() => {
  const withHW = subjects.value.filter((s) => linesOf(s).length > 0)
  const n = withHW.length
  if (!n) return null
  const done = withHW.filter((s) => isSubjectDone(s)).length
  if (done === 0) return null
  const pct = Math.round((done / n) * 100)
  return { text: `✅ 已完成 ${done}/${n}（${pct}%）`, pct }
})

/* ---------- 全部完成 → 恭喜弹窗 ----------
 * 长作业不参与「今天做完没做完」的判定（可能还有两周才到期，卡着弹窗会让全班永远见不到），
 * 只在弹窗里提醒一句。没作业 ≠ 全部完成，不能弹。 */
function isAllHomeworkDone(subjState) {
  const subs = Object.keys(subjState || {})
  if (!subs.length) return false
  return subs.every((s) => {
    const x = subjState[s] || {}
    // lines 传进来是行数组；老调用方也可能传数字。数组直接 Number() 会得到 NaN，
    // 结果每科都被判成「没有作业」→ 永远不弹，这里必须按数组长度取。
    const lines = Array.isArray(x.lines) ? x.lines.length : Number(x.lines) || 0
    if (lines <= 0) return false
    const marked = new Set((x.items || []).map(Number))
    // 一个逐项下标都没有：早期客户端只存整科标记，只能信它
    if (!marked.size) return !!x.done
    for (let i = 0; i < lines; i++) if (!marked.has(i)) return false
    return true
  })
}
/** 真实日历日期（本地时区），用于「今天」判定。
 *  /api/today 有一套学校口径（8 点前算前一天），不能拿来判「是不是今天」——
 *  否则 7:50 打开时会把昨天当成今天，昨天全勾完就误弹「今日作业完成」。 */
function calendarTodayYmd() {
  const d = new Date()
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
}
function todayProgress() {
  const cur = currentDate.value
  if (!cur || !todayDate.value || cur !== todayDate.value) return null // 翻历史不弹窗打扰
  // 时间也必须是当天：8 点前 /api/today 指向昨天，此时日历已经翻页，
  // 显示的那天完成得再全也不是「今天完成了」，不能弹。
  if (cur !== calendarTodayYmd()) return null
  const subjState = {}
  subjects.value.forEach((s) => {
    const lines = linesOf(s)
    if (!lines.length) return
    subjState[s] = {
      lines,
      done: !!doneStore.done[`${cur}/${s}`],
      items: doneStore.checkedItemIndexes(cur, s),
    }
  })
  // 长作业接口挂了也要能庆祝：只是弹窗里少一句提醒，不能因此整个不弹
  return {
    allSubjDone: isAllHomeworkDone(subjState),
    pendingLong: longHwsLoaded.value ? longHws.value.filter((h) => !doneStore.done[`long/${h.id}`]) : [],
  }
}
function celebrateIfDone() {
  if (celebrated || !auth.isLogin) return false
  const p = todayProgress()
  if (!p || !p.allSubjDone) return false
  celebrated = true
  congratsPending.value = p.pendingLong
  return true
}
/* 打勾后立刻问一次，再补问一次（350ms）：刚打开页面就飞快打勾时，
 * 作业内容/长作业名单可能还在路上，当场判定不通过就再没事件触发了。 */
function maybeCelebrate() {
  if (celebrateIfDone()) return
  setTimeout(celebrateIfDone, 350)
}

/* ---------- 数据加载 ---------- */
// 翻日期/刷新可能并发：只认最后一次请求的结果，避免慢请求回头覆盖新日期
let loadSeq = 0
let longSeq = 0
let disposed = false
const targetDate = ref('')
const calendarDate = ref(calendarTodayYmd())
async function loadMemo(date) {
  if (disposed) return
  const seq = ++loadSeq
  targetDate.value = date
  calendarDate.value = calendarTodayYmd()
  const url = date ? `/api/memo?date=${encodeURIComponent(date)}` : '/api/memo'
  try {
    const data = await api.get(url)
    if (seq !== loadSeq) return
    await doneStore.loadDoneState(data.date)
    if (seq !== loadSeq) return
    if (currentDate.value && currentDate.value !== data.date) {
      modalSubject.value = ''
      banner.value = ''
      congratsPending.value = null
    }
    memoData.value = data
    if (route.query.date !== data.date) {
      const query = { ...route.query, date: data.date }
      if (!loading.value) delete query.subject
      await router.replace({ query })
    }
    return seq === loadSeq
  } catch (e) {
    if (seq === loadSeq) throw e
  } finally {
    if (seq === loadSeq) targetDate.value = ''
  }
}

async function loadLongHws() {
  const seq = ++longSeq
  try {
    const r = await api.get('/api/long-homeworks')
    if (disposed || seq !== longSeq) return
    longHws.value = r.longHomeworks || []
    longHwsLoaded.value = true
    // 名单到齐后再判一次：要是同学在它到之前就把最后一科勾完了，这一下能把弹窗补上
    celebrateIfDone()
  } catch (e) {
    if (disposed || seq !== longSeq) return
    ui.toast(`长作业加载失败：${e.message}`, 'err')
    longHwsLoaded.value = false
  }
  maybeCelebrate()
}

function shiftDay(delta) {
  if (!currentDate.value) return
  loadMemo(shiftDateStr(targetDate.value || currentDate.value, delta)).catch((e) => ui.toast(e.message, 'err'))
}
function onPickDate(e) {
  const date = e.target.value
  e.target.value = targetDate.value || currentDate.value
  if (date) loadMemo(date).catch((err) => ui.toast(err.message, 'err'))
}
async function goToday() {
  const seq = loadSeq
  try {
    const today = await api.get('/api/today')
    if (disposed || seq !== loadSeq) return
    todayDate.value = today.date
    await loadMemo(today.date)
    loadLongHws()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}

/* ---------- override 提示条 ---------- */
const overrideTip = computed(() => {
  const d = memoData.value
  if (!d || !d.overrideActive || !d.overrideDate) return ''
  // 只写被设置的那一天，别用 currentDate——那样一翻日历提示条就跟着变
  const multi = d.overrideFrom && d.overrideTo && d.overrideTo !== d.overrideFrom
  return `管理员已设置：${multi ? d.overrideFrom + ' ~ ' + d.overrideTo + ' 期间' : '今天'}默认显示 ${d.overrideDate}`
})

/* ---------- 模态事件 ---------- */
async function onSaved(subject) {
  modalSubject.value = ''
  try {
    if (!(await loadMemo(currentDate.value))) return
    // 作业项数变化后，旧的逐项打勾记录可能失效：按新内容重算该科整体完成状态
    syncSubject(subject)
    loadLongHws()
    maybeCelebrate()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}
async function onRestored(subject) {
  try {
    if (!(await loadMemo(currentDate.value))) return
    syncSubject(subject)
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}
const reloadMemo = () => loadMemo(currentDate.value)

/* ---------- WS ---------- */
let offMemo = null
let offLong = null
let offDone = null
let offReconnect = null
const onOnline = () => doneStore.retryPendingSync()

onMounted(async () => {
  try {
    const today = await api.get('/api/today')
    if (disposed) return
    todayDate.value = today.date
    // 支持从班级日历/课表跳转直达：?date=YYYY-MM-DD / ?subject=学科
    const qs = route.query
    const okDate = typeof qs.date === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(qs.date) && shiftDateStr(qs.date, 0) === qs.date
    await loadMemo(okDate ? qs.date : today.date)
    if (disposed) return
    loadLongHws()
    if (qs.subject && subjects.value.includes(qs.subject)) modalSubject.value = String(qs.subject)
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    loading.value = false
  }
  if (disposed) return
  // 断网时打勾留在待补传队列里，网一回来就自动补上
  window.addEventListener('online', onOnline)
  offMemo = onWs('memo-update', (msg) => {
    if (!msg) return
    if (auth.user && msg.by && msg.by === auth.user.username) return // 非本人编辑才提示
    // 正在改某一科时不打断：给个横幅，点一下再刷新。
    // 没在编辑就直接同步过来 —— 别人改完作业，这台设备立刻就是新的。
    if (modalSubject.value) {
      banner.value = `备忘录有更新（${msg.date}），点击刷新查看`
      return
    }
    if (msg.date && currentDate.value && msg.date !== currentDate.value) {
      ui.toast(`📚 ${msg.date} 的作业已更新`)
      return
    }
    loadMemo(targetDate.value || currentDate.value)
      .then(() => ui.toast('📚 作业已更新'))
      .catch((e) => ui.toast(e.message, 'err'))
  })
  offLong = onWs('longhw', () => loadLongHws())
  // 同一个账号在别的设备上勾了作业 → 这台设备也立刻跟上
  offDone = onWs('homework-done', () => {
    if (currentDate.value) doneStore.loadDoneState(targetDate.value || currentDate.value)
  })
  // 断线期间错过的更新不会重放：重连后按当前日期补拉一次
  offReconnect = onWsReconnect(() => {
    if (currentDate.value) loadMemo(targetDate.value || currentDate.value).catch((e) => ui.toast(e.message, 'err'))
    loadLongHws()
  })
})
onBeforeUnmount(() => {
  disposed = true
  loadSeq++
  doneStore.dispose()
  window.removeEventListener('online', onOnline)
  if (offMemo) offMemo()
  if (offLong) offLong()
  if (offDone) offDone()
  if (offReconnect) offReconnect()
})

function dismissBanner() {
  banner.value = ''
  loadMemo(currentDate.value).catch((e) => ui.toast(e.message, 'err'))
}
</script>

<template>
  <div class="memo-page">
    <!-- WS 更新横幅（顶部） -->
    <div v-if="banner" class="update-banner" @click="dismissBanner">{{ banner }}</div>

    <!-- 顶部工具行：问候/进度在左，统计/返回今天/日期选择在右 -->
    <div class="top-row">
      <div class="top-left">
        <span class="pill greet">👋 {{ greeting }}</span>
        <span
          v-if="progress"
          class="pill progress"
          :style="{ background: `linear-gradient(90deg, color-mix(in srgb, var(--ok) 28%, transparent) ${progress.pct}%, transparent ${progress.pct}%)` }"
        >{{ progress.text }}</span>
      </div>
      <div class="top-right">
        <RouterLink to="/stats" class="btn ghost" title="作业量统计">📊 统计</RouterLink>
        <button v-if="currentDate && currentDate !== todayDate" class="btn ghost" @click="goToday">返回今天</button>
        <input type="date" class="input date-input" :disabled="loading" :value="targetDate || currentDate" title="选择日期查看历史备忘录" @change="onPickDate" />
      </div>
    </div>

    <!-- 日期大字 + 左右翻页 -->
    <div class="date-hero">
      <button class="nav-btn" title="前一天" @click="shiftDay(-1)">‹</button>
      <div class="date-big">
        {{ dateLabel }}
        <span v-if="memoData?.isYesterday" class="yesterday">（昨日备忘录）</span>
      </div>
      <button class="nav-btn" title="后一天" @click="shiftDay(1)">›</button>
    </div>

    <!-- 学期进度行 -->
    <div v-if="memoData?.term?.configured" class="term-line">
      今天是 {{ memoData.term.academicYear }}学年第{{ memoData.term.week }}周第{{ memoData.term.weekDay }}天（合第{{ memoData.term.dayNo }}天）
      &nbsp;·&nbsp; 本学期共 {{ memoData.term.totalDays }} 天 &nbsp;·&nbsp; 进度 {{ memoData.term.progress }}%
      <span class="term-bar"><span :style="{ width: memoData.term.progress + '%' }"></span></span>
    </div>

    <!-- override 提示条 + 管理入口 -->
    <div class="ov-row">
      <div v-if="overrideTip" class="override-tip">📌 {{ overrideTip }}</div>
      <button v-if="isAdmin" class="btn ghost" @click="ovOpen = !ovOpen">📌 默认显示设置</button>
    </div>

    <!-- 默认显示管理面板 -->
    <OverridePanel v-if="ovOpen" @close="ovOpen = false" @changed="goToday" />

    <!-- 打勾待同步提示条（断网时出现，点一下重试） -->
    <div v-if="pendingCount" class="sync-tip" @click="doneStore.retryPendingSync()">
      ⚠️ {{ pendingCount }} 项打勾还没同步上去，联网后会自动补传（点这里重试）
    </div>

    <!-- 学科卡片网格 -->
    <div v-if="loading" class="card loading-card">加载中…</div>
    <div v-else class="memo-grid" :inert="!!targetDate && targetDate !== currentDate">
      <div
        v-for="(s, idx) in subjects"
        :key="s"
        class="subject-card"
        :class="{ 'is-done': isSubjectDone(s) }"
        :style="{ animationDelay: idx * 40 + 'ms' }"
        @click="modalSubject = s"
      >
        <button
          v-if="linesOf(s).length"
          type="button"
          class="done-mark"
          :class="{ checked: isSubjectDone(s) }"
          :title="isSubjectDone(s) ? '取消完成' : '标记完成'"
          @click.stop="toggleSubjectDone(s)"
        >
          {{ isSubjectDone(s) ? '✓' : '' }}
        </button>
        <div class="subject-head">
          <span class="sicon">{{ subjectIcon(s) }}</span>{{ s }}
        </div>
        <div class="subject-body">
          <div v-if="linesOf(s).length" class="rich" v-html="previews[s]"></div>
          <div v-if="!linesOf(s).length && !lhsOf(s).length" class="body-empty">暂无作业</div>
        </div>
        <!-- 长作业正文直接铺在卡片上（放在 body 外，不受 3 行截断影响） -->
        <div v-if="lhsOf(s).length" class="card-lh">
          <div class="card-lh-head">📌 长作业 · {{ lhsOf(s).length }} 项</div>
          <div
            v-for="hw in lhsOf(s)"
            :key="hw.id"
            class="card-lh-item"
            :class="{ 'is-done': doneStore.done['long/' + hw.id] }"
          >
            <div class="card-lh-text">{{ hw.content }}</div>
            <div class="card-lh-due">{{ dueText(hw.due) }}</div>
          </div>
        </div>
      </div>
    </div>

    <!-- 学科详情模态 -->
    <SubjectModal
      v-if="modalSubject"
      :subject="modalSubject"
      :memo="memos[modalSubject] || {}"
      :date="currentDate"
      :today-date="calendarDate"
      :long-hws="longHws"
      :done-store="doneStore"
      :is-admin="isAdmin"
      :is-super="isSuper"
      :reload="reloadMemo"
      :sync-subject="syncSubject"
      @close="modalSubject = ''"
      @saved="onSaved"
      @restored="onRestored"
      @checked="maybeCelebrate"
      @long-changed="loadLongHws"
      @open-long-panel="(s) => (lhPanel = { open: true, subject: s })"
    />

    <!-- 长作业新增浮层（独立于模态层级，关详情框不丢填写内容） -->
    <LongHwPanel
      :open="lhPanel.open"
      :subjects="subjects"
      :today-date="calendarDate"
      :preselect="lhPanel.subject"
      @close="lhPanel.open = false"
      @added="loadLongHws"
    />

    <!-- 全部完成恭喜弹窗（canvas 礼炮，约 6 秒自停） -->
    <CongratsOverlay v-if="congratsPending" :pending-long="congratsPending" @close="congratsPending = null" />
  </div>
</template>

<style scoped>
.memo-page {
  display: flex;
  flex-direction: column;
}

/* ---------- 更新横幅 ---------- */
.update-banner {
  margin-bottom: 12px;
  padding: 10px 16px;
  border-radius: var(--radius-sm);
  background: var(--accent-grad);
  color: #fff;
  font-size: 13.5px;
  font-weight: 600;
  text-align: center;
  cursor: pointer;
  box-shadow: var(--shadow);
}

/* ---------- 顶部工具行 ---------- */
.top-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 6px;
}
.top-left,
.top-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
.pill {
  display: inline-flex;
  align-items: center;
  padding: 6px 14px;
  border-radius: 999px;
  font-size: 13.5px;
  font-weight: 600;
  border: 1px solid var(--line);
}
.pill.greet {
  background: var(--panel);
}
.pill.progress {
  background: var(--panel);
  color: var(--ok);
  border-color: var(--ok);
}
.date-input {
  width: auto;
  padding: 6px 10px;
}

/* ---------- 日期大字 ---------- */
.date-hero {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 14px;
  margin: 10px 0 4px;
}
.date-big {
  font-size: clamp(22px, 4.5vw, 34px);
  font-weight: 800;
  letter-spacing: 0.5px;
  text-align: center;
}
.date-big .yesterday {
  font-size: 14px;
  font-weight: 600;
  color: var(--warn);
  margin-left: 6px;
  vertical-align: middle;
}
.nav-btn {
  width: 38px;
  height: 38px;
  border-radius: 50%;
  border: 1px solid var(--line);
  background: var(--panel);
  color: var(--text);
  font-size: 22px;
  line-height: 1;
  cursor: pointer;
  display: grid;
  place-items: center;
  transition: all 0.15s ease;
  flex-shrink: 0;
}
.nav-btn:hover {
  border-color: var(--accent);
  color: var(--accent-strong);
  background: var(--hover);
}

/* ---------- 学期进度行 ---------- */
.term-line {
  text-align: center;
  font-size: 12.5px;
  color: var(--text-dim);
  margin: 2px 0 14px;
}
.term-bar {
  display: inline-block;
  width: 120px;
  height: 6px;
  border-radius: 999px;
  background: var(--hover);
  overflow: hidden;
  vertical-align: middle;
  margin-left: 6px;
}
.term-bar > span {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--accent-grad);
}

/* ---------- override / 同步提示 ---------- */
.ov-row {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 10px;
  flex-wrap: wrap;
  margin-bottom: 12px;
}
.override-tip {
  font-size: 12.5px;
  color: var(--warn);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: 999px;
  padding: 5px 14px;
}
.sync-tip {
  margin: 0 auto 14px;
  padding: 9px 16px;
  border-radius: 12px;
  cursor: pointer;
  background: color-mix(in srgb, var(--warn) 12%, transparent);
  border: 1px solid var(--warn);
  color: var(--warn);
  font-size: 13px;
  font-weight: 600;
  text-align: center;
  max-width: 640px;
}
.sync-tip:hover {
  filter: brightness(0.97);
}

/* ---------- 学科卡片网格 ---------- */
.loading-card {
  text-align: center;
  color: var(--text-dim);
  padding: 50px;
}
.memo-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
  gap: 14px;
}
@media (max-width: 640px) {
  .memo-grid {
    grid-template-columns: 1fr;
  }
}
.subject-card {
  position: relative;
  padding: 16px 16px 14px;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel);
  box-shadow: var(--shadow);
  cursor: pointer;
  min-height: 118px;
  transition: border-color 0.15s ease, transform 0.15s ease, box-shadow 0.15s ease;
  animation: cardIn 0.35s ease both;
}
.subject-card:hover {
  border-color: var(--accent);
  transform: translateY(-2px);
  box-shadow: var(--shadow-lg);
}
.subject-card.is-done {
  border-color: var(--ok);
  background: color-mix(in srgb, var(--ok) 8%, var(--panel));
}
.subject-card.is-done .subject-body {
  text-decoration: line-through;
  color: var(--text-dim);
}
.subject-head {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 15.5px;
  font-weight: 700;
  margin-bottom: 8px;
  padding-right: 26px;
}
.sicon {
  font-size: 18px;
}
.subject-body {
  font-size: 13px;
  line-height: 1.65;
  color: var(--text);
  word-break: break-word;
  display: -webkit-box;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
  overflow: hidden;
}
.subject-body .rich {
  display: inline;
}
.body-empty {
  color: var(--text-dim);
  font-style: italic;
}
.done-mark {
  position: absolute;
  top: 12px;
  right: 12px;
  width: 26px;
  height: 26px;
  border-radius: 50%;
  /* 未选中也要看得清：深灰描边 + 实底（--input-border 在玻璃主题下是半透明白，白卡上隐形） */
  border: 2px solid color-mix(in srgb, var(--text) 32%, transparent);
  background: var(--panel-solid);
  color: #fff;
  font-size: 15px;
  line-height: 1;
  cursor: pointer;
  display: grid;
  place-items: center;
  padding: 0;
  transition: all 0.15s ease;
  z-index: 1;
}
.done-mark:hover {
  border-color: var(--ok);
  transform: scale(1.08);
}
.done-mark.checked {
  background: var(--ok);
  border-color: var(--ok);
}
/* 卡片上的长作业正文块：另一种浅色（橙黄），与当天作业一眼区分；
   放在 subject-body 外，不被 3 行截断 */
.card-lh {
  margin-top: 8px;
  padding: 7px 9px 8px;
  border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
  background: color-mix(in srgb, var(--warn) 10%, transparent);
  border-radius: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.card-lh-head {
  font-size: 11.5px;
  font-weight: 800;
  color: var(--warn);
  letter-spacing: 0.02em;
}
.card-lh-item {
  border-left: 2px solid color-mix(in srgb, var(--warn) 55%, transparent);
  padding-left: 8px;
  font-size: 12.5px;
  line-height: 1.55;
}
.card-lh-text {
  color: var(--text);
  word-break: break-word;
}
.card-lh-item.is-done {
  /* 完成态与当天作业统一：绿底 + 绿框 + 划线 */
  border-left-color: transparent;
  border: 1px solid color-mix(in srgb, var(--ok) 45%, transparent);
  border-radius: 7px;
  background: color-mix(in srgb, var(--ok) 10%, transparent);
  padding: 5px 8px;
}
.card-lh-item.is-done .card-lh-text {
  color: var(--text-dim);
  text-decoration: line-through;
}
.card-lh-due {
  font-size: 11px;
  color: var(--text-dim);
}
@keyframes cardIn {
  from {
    opacity: 0;
    transform: translateY(10px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@media (prefers-reduced-motion: reduce) {
  .subject-card {
    animation: none;
  }
}
</style>
