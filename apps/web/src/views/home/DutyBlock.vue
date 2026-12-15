<script setup>
// 今日值日块：按 todaySchoolDay（调休=补的那天，dow 非 1-5 表示不上课）+ 单双周（termWeek 奇偶）取 jobs，
// 渲染「任务：负责人」chip。口径与值日表页一致。
import { computed, onMounted, ref } from 'vue'
import { getDuty } from './homeData'

const state = ref('loading') // loading | ready | error
const duty = ref(null)

onMounted(async () => {
  try {
    duty.value = await getDuty()
    state.value = 'ready'
  } catch {
    state.value = 'error'
  }
})

/* 今天该看周几的值日：服务端 todaySchoolDay 会把调休补课日指向「补的那天」、
 * 放假日标成 dow=0；拿不到就退回日历星期。第 1 周 = 单周。 */
const today = computed(() => {
  const d = duty.value
  if (!d) return null
  const parity = (d.termWeek || 1) % 2 === 1 ? 'odd' : 'even'
  const sd = d.todaySchoolDay
  let dow
  if (sd && typeof sd.dow === 'number') dow = sd.dow
  else {
    const g = new Date().getDay()
    dow = g === 0 ? 7 : g
  }
  if (!(dow >= 1 && dow <= 5)) return { off: true, name: (sd && sd.name) || '' }
  const week = (d.duty && d.duty[parity]) || {}
  const cell = week[dow] !== undefined ? week[dow] : week[String(dow)]
  const jobs = cell && !Array.isArray(cell) && Array.isArray(cell.jobs) ? cell.jobs : []
  return { off: false, jobs }
})
</script>

<template>
  <div v-if="state === 'loading'" class="notice-empty">加载中…</div>
  <div v-else-if="state === 'error'" class="notice-empty">值日加载失败</div>
  <template v-else>
    <div v-if="today && today.off" class="notice-empty">
      今天{{ today.name ? `「${today.name}」` : '' }}不上课，没有值日安排
    </div>
    <div v-else-if="today && !today.jobs.length" class="notice-empty">今天还没有排值日</div>
    <div v-else-if="today" class="duty-row">
      <span v-for="(j, i) in today.jobs" :key="i" class="duty-chip">{{ j.t }}：<b>{{ j.w || '—' }}</b></span>
    </div>
  </template>
</template>

<style scoped>
.duty-row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.duty-chip {
  font-size: 13px;
  border-radius: 10px;
  padding: 5px 11px;
  background: var(--hover);
  background: color-mix(in srgb, var(--accent) 10%, var(--panel-solid));
  border: 1px solid var(--line);
  color: var(--accent-strong);
}
.duty-chip b {
  font-weight: 800;
}
.notice-empty {
  border: 1px dashed var(--line);
  border-radius: var(--radius);
  padding: 24px;
  text-align: center;
  color: var(--text-dim);
  font-size: 13.5px;
}
</style>
