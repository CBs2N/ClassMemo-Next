<script setup>
// 倒计时小条：GET /api/countdown。daysLeft 负数过滤、升序；0 显示「就是今天」；
// 功能关闭 / 没有条目 / 接口失败时整块不渲染（不留空壳）。
import { onMounted, ref } from 'vue'
import { api } from '../../api/client'

const items = ref([])

onMounted(async () => {
  try {
    const cd = await api.get('/api/countdown')
    if (!cd || !cd.enabled) return
    items.value = (cd.items || [])
      .filter((it) => it && Number(it.daysLeft) >= 0)
      .sort((a, b) => a.daysLeft - b.daysLeft)
  } catch {
    items.value = []
  }
})
</script>

<template>
  <div v-if="items.length" class="countdown-row">
    <div v-for="(it, i) in items" :key="i" class="cd-pill" :class="{ today: it.daysLeft === 0 }">
      <span class="cd-label">{{ it.label }}</span>
      <span class="cd-days">{{ it.daysLeft === 0 ? '就是今天' : `${it.daysLeft}天` }}</span>
    </div>
  </div>
</template>

<style scoped>
.countdown-row {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
  align-items: center;
}
.cd-pill {
  display: flex;
  align-items: center;
  gap: 7px;
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: 13px;
  padding: 5px 12px;
  box-shadow: var(--shadow);
  animation: popIn 0.35s ease both;
  transition: transform 0.15s;
}
.cd-pill:hover {
  transform: translateY(-2px);
}
.cd-label {
  font-size: 13px;
  font-weight: 700;
  color: var(--text);
}
.cd-days {
  font-size: 13.5px;
  font-weight: 800;
  color: var(--accent-strong);
}
.cd-pill.today {
  border-color: var(--danger);
}
.cd-pill.today .cd-days {
  color: var(--danger);
}
@keyframes popIn {
  from {
    opacity: 0;
    transform: scale(0.9);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
</style>
