<script setup>
// 今日作业块（只读，打勾在备忘录页）：一科一卡，富文本颜色/高亮保留（rtLines 已净化）。
// 整科完成 → 绿色框卡片 + 条目划线 + 绿色 ✓ + 「✓ 已完成」；点卡跳 /memo?date=。
// 卡片宽度按作业量定：≥4 条分两栏（--cols2）、纯文本 ≥32 字加宽（--wide）。
import { computed, onMounted, onBeforeUnmount, ref } from 'vue'
import { RouterLink } from 'vue-router'
import { api } from '../../api/client'
import { rtLines } from '../../utils/richtext'
import { refreshDone, getMemo } from './homeData'
import { subjectIcon } from './subjectIcons'

const HW_COLS2_ITEMS = 4 // 4 条以上才分两栏（两栏最少 2+2 才不难看）
const HW_WIDE_CHARS = 32 // 条目不多但每条都长也算「多」：只加宽不分栏（分栏反而折行更多）

const state = ref('loading') // loading | ready | error
const cards = ref([])
const finished = ref(0)
const total = ref(0)
const longDoneMap = ref({}) // 长作业完成态：id -> bool

const memoDate = ref('')
const memoUrl = computed(() => ({ path: '/memo', query: memoDate.value ? { date: memoDate.value } : {} }))
let requestId = 0

async function load() {
  const id = ++requestId
  state.value = 'loading'
  try {
    const [memo, doneData, longResult] = await Promise.all([
      getMemo(),
      refreshDone().catch(() => null), // 打勾数据拿不到也要显示作业本身
      api.get('/api/long-homeworks').catch(() => null),
    ])
    if (id !== requestId) return
    memoDate.value = memo.date || ''
    const memos = (memo && memo.memos) || {}
    const subjects = memo && Array.isArray(memo.subjects) && memo.subjects.length ? memo.subjects : Object.keys(memos)
    const doneSub = (doneData && doneData.subjects) || {}
    // 长作业：正文直接铺在学科卡上（拉不到就当没有，不能因此整个块报错）
    const lhs = (longResult && longResult.longHomeworks) || []
    const longDone = (doneData && doneData.long) || {} // id -> bool
    const longBySubj = {}
    lhs.forEach((h) => {
      if (!longBySubj[h.subject]) longBySubj[h.subject] = []
      longBySubj[h.subject].push(h)
    })
    let fin = 0
    let tot = 0
    const list = []
    subjects.forEach((subj) => {
      const lines = rtLines((memos[subj] || {}).content)
      const subjLhs = longBySubj[subj] || []
      if (!lines.length && !subjLhs.length) return // 既没当天作业也没长作业的学科不上主页
      const st = doneSub[subj] || {}
      const itemDone = Array.isArray(st.items) ? st.items : []
      // 以逐项下标为准：st.done 是历史快照，老师后来加作业它不会自动失效。
      // 只有「一个下标都没有」的老记录才退回去信整科标记。
      const allDone = itemDone.length
        ? lines.every((_, i) => itemDone.indexOf(i) >= 0)
        : !!st.done
      // 完成度统计只看当天作业（长作业可能还剩两周，卡着会让全班永远见不到「全部完成」）
      if (lines.length) {
        tot++
        if (allDone) fin++
      }
      // 宽度/条数一律按纯文本算（html 里有 span 标签会虚增长度）
      const chars = lines.map((l) => l.text).join('').length
      list.push({
        subject: subj,
        lines,
        lhs: subjLhs,
        itemDone,
        allDone: lines.length ? allDone : false,
        wholeDone: lines.length ? !!st.done : false,
        wide: lines.length >= HW_COLS2_ITEMS || chars >= HW_WIDE_CHARS,
        cols2: lines.length >= HW_COLS2_ITEMS,
      })
    })
    cards.value = list
    finished.value = fin
    total.value = tot
    longDoneMap.value = longDone
    state.value = 'ready'
  } catch {
    if (id === requestId) state.value = 'error'
  }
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

function onVisible() {
  if (document.visibilityState === 'visible') load()
}
onMounted(() => {
  load()
  document.addEventListener('visibilitychange', onVisible)
})
onBeforeUnmount(() => {
  requestId++
  document.removeEventListener('visibilitychange', onVisible)
})

function isDone(card, i) {
  // 与 allDone 同口径：有逐项下标就只认下标，别让老师新加的行跟着整科标记一起被划线
  return card.itemDone.length ? card.itemDone.includes(i) : card.wholeDone
}
</script>

<template>
  <div v-if="state === 'loading'" class="notice-empty">作业加载中…</div>
  <div v-else-if="state === 'error'" class="notice-empty">作业加载失败</div>
  <template v-else>
    <div v-if="!cards.length" class="notice-empty">今天没有作业 🎉</div>
    <template v-else>
      <div v-if="finished && finished === total" class="hw-all-done">🎉 今天的作业全部完成，收工愉快！</div>
      <div v-else-if="finished" class="hw-sum">✓ 已完成 {{ finished }}/{{ total }} 科</div>
      <div class="hw-grid">
        <RouterLink
          v-for="c in cards"
          :key="c.subject"
          class="hw-card"
          :class="{ 'hw-card--wide': c.wide, 'hw-card--cols2': c.cols2, 'is-done': c.allDone }"
          :to="memoUrl"
          title="去备忘录查看/打勾"
        >
          <div class="hw-subj">
            {{ subjectIcon(c.subject) }} {{ c.subject }}
            <span v-if="c.allDone" class="hw-tick">✓ 已完成</span>
          </div>
          <ul v-if="c.lines.length" class="hw-items">
            <li v-for="(l, i) in c.lines" :key="i" class="hw-item" :class="{ done: isDone(c, i) }" v-html="l.html"></li>
          </ul>
          <!-- 长作业正文：注明是长作业，带截止时间，勾过就划线 -->
          <div v-if="c.lhs.length" class="hw-long">
            <div class="hw-long-head">📌 长作业 · {{ c.lhs.length }} 项</div>
            <div
              v-for="hw in c.lhs"
              :key="hw.id"
              class="hw-long-item"
              :class="{ done: longDoneMap[hw.id] }"
            >
              <div class="hw-long-text">{{ hw.content }}</div>
              <div class="hw-long-due">{{ dueText(hw.due) }}</div>
            </div>
          </div>
        </RouterLink>
      </div>
    </template>
  </template>
</template>

<style scoped>
.hw-sum {
  font-size: 12.5px;
  font-weight: 700;
  color: var(--ok);
  margin-bottom: 6px;
  text-align: right;
}
.hw-all-done {
  font-size: 13px;
  font-weight: 800;
  color: var(--ok);
  background: color-mix(in srgb, var(--ok) 12%, var(--panel-solid));
  border: 1px solid var(--ok);
  border-radius: 999px;
  padding: 6px 14px;
  margin-bottom: 8px;
  text-align: center;
}
/* 一科一卡拼成无缝网格：整块当面板（圆角+外框+overflow:hidden），格子之间只有 1px 分隔线 */
.hw-grid {
  display: flex;
  flex-wrap: wrap;
  gap: 1px;
  background: var(--line);
  border: 1px solid var(--line);
  border-radius: var(--radius);
  overflow: hidden;
}
.hw-card {
  display: block;
  background: var(--panel-solid);
  padding: 9px 12px;
  flex: 1 1 170px;
  color: var(--text);
  text-decoration: none;
  transition: background 0.15s;
}
.hw-card:hover {
  background: var(--hover);
  text-decoration: none;
}
.hw-card--wide {
  flex: 2 1 350px;
}
/* 完成态：绿底 + 明确绿框，和旧版 .subject-card.is-done 对齐 */
.hw-card.is-done {
  background: color-mix(in srgb, var(--ok) 12%, var(--panel-solid));
  outline: 2px solid var(--ok);
  outline-offset: -2px;
}
.hw-card.is-done .hw-subj {
  color: var(--ok);
}
.hw-card--cols2 .hw-items {
  columns: 2;
  column-gap: 16px;
}
.hw-card--cols2 .hw-item {
  break-inside: avoid; /* 一条作业别被腰斩到两列 */
}
.hw-subj {
  font-size: 13.5px;
  font-weight: 800;
  color: var(--accent-strong);
  display: flex;
  align-items: center;
  gap: 5px;
}
.hw-tick {
  margin-left: auto;
  font-size: 11.5px;
  font-weight: 800;
  color: var(--ok);
  background: color-mix(in srgb, var(--ok) 14%, transparent);
  border: 1px solid var(--ok);
  border-radius: 999px;
  padding: 1px 8px;
  white-space: nowrap;
}
.hw-items {
  margin: 7px 0 0;
  padding: 0;
  list-style: none;
}
.hw-item {
  position: relative;
  padding-left: 15px;
  font-size: 13px;
  line-height: 1.6;
  color: var(--text);
  word-break: break-word;
}
.hw-item::before {
  content: '·';
  position: absolute;
  left: 5px;
  color: var(--text-dim);
}
.hw-item.done {
  color: var(--text-dim);
  text-decoration: line-through;
}
.hw-item.done::before {
  content: '✓';
  left: 1px;
  color: var(--ok);
  font-weight: 900;
}
/* 长作业块：另一种浅色（橙黄），与当天作业一眼区分 */
.hw-long {
  margin-top: 8px;
  padding: 7px 9px 8px;
  border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
  background: color-mix(in srgb, var(--warn) 10%, transparent);
  border-radius: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.hw-long-head {
  font-size: 11.5px;
  font-weight: 800;
  color: var(--warn);
  letter-spacing: 0.02em;
}
.hw-long-item {
  border-left: 2px solid color-mix(in srgb, var(--warn) 55%, transparent);
  padding-left: 8px;
  font-size: 12.5px;
  line-height: 1.55;
}
.hw-long-text {
  color: var(--text);
  word-break: break-word;
}
.hw-long-item.done {
  /* 完成态与当天作业统一：绿底 + 绿框 + 划线 */
  border-left-color: transparent;
  border: 1px solid color-mix(in srgb, var(--ok) 45%, transparent);
  border-radius: 7px;
  background: color-mix(in srgb, var(--ok) 10%, transparent);
  padding: 5px 8px;
}
.hw-long-item.done .hw-long-text {
  color: var(--text-dim);
  text-decoration: line-through;
}
.hw-long-due {
  font-size: 11px;
  color: var(--text-dim);
}
.notice-empty {
  border: 1px dashed var(--line);
  border-radius: var(--radius);
  padding: 24px;
  text-align: center;
  color: var(--text-dim);
  font-size: 13.5px;
}
/* 窄屏一列到底：挤成两列会把学科名和条目都压断 */
@media (max-width: 880px) {
  .hw-card,
  .hw-card--wide {
    flex-basis: 100%;
  }
  .hw-card--cols2 .hw-items {
    columns: 1;
  }
}
</style>
