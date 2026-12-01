<script setup>
// 问候语小条：按当前时段显示（与旧版 home.js 的 setGreeting 口径一致）。
import { computed } from 'vue'

const text = computed(() => {
  const h = new Date().getHours()
  const t = h < 6 ? '夜深了' : h < 12 ? '早上好' : h < 14 ? '中午好' : h < 18 ? '下午好' : '晚上好'
  return `👋 ${t}`
})
</script>

<template>
  <div class="greet-pill">{{ text }}</div>
</template>

<style scoped>
.greet-pill {
  background: var(--hover);
  border: 1px solid var(--line);
  padding: 5px 14px;
  border-radius: 20px;
  font-size: 13.5px;
  font-weight: 700;
  color: var(--accent-strong);
  box-shadow: var(--shadow);
  animation: fadeUp 0.4s ease both;
}
@keyframes fadeUp {
  from {
    opacity: 0;
    transform: translateY(8px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
</style>
