<script setup>
// 天气迷你块：GET /api/weather 简要信息，整块可点跳 /weather。
// 拿不到数据（接口失败或 ok:false）就把整块藏起来——首页少一块，比挂一句「加载失败」体面。
import { computed, onMounted, ref } from 'vue'
import { RouterLink } from 'vue-router'
import { api } from '../../api/client'

const w = ref(null)

onMounted(async () => {
  try {
    const r = await api.get('/api/weather')
    w.value = r && r.ok && r.current ? r : null
  } catch {
    w.value = null
  }
})

const range = computed(() => {
  const t = (w.value && w.value.today) || {}
  return t.min == null || t.max == null ? '' : `${t.min}° ~ ${t.max}°`
})
const rain = computed(() => {
  const t = (w.value && w.value.today) || {}
  return Number(t.precipProb) > 0 ? ` · 💧${t.precipProb}%` : ''
})
const next3 = computed(() => ((w.value && w.value.days) || []).slice(1, 4))
</script>

<template>
  <RouterLink v-if="w" to="/weather" class="wx-card" title="未来 7 天和逐小时预报">
    <span class="wx-now">
      <span class="wx-icon">{{ w.current.icon || '🌡️' }}</span>
      <span>
        <span class="wx-temp">{{ w.current.temp }}°</span>
        <span class="wx-city">{{ w.city || '' }}</span>
      </span>
    </span>
    <span class="wx-brief">{{ w.current.text || '' }}{{ range ? ' ' + range : '' }}{{ rain }}</span>
    <span class="spacer"></span>
    <span class="wx-next">
      <span v-for="(d, i) in next3" :key="i">{{ d.weekday || '' }} {{ d.icon || '' }} {{ d.min }}°~{{ d.max }}°</span>
    </span>
    <span class="wx-more">详情 →</span>
  </RouterLink>
</template>

<style scoped>
.wx-card {
  display: flex;
  align-items: center;
  gap: 14px;
  flex-wrap: wrap;
  text-decoration: none;
  color: var(--text);
  background: var(--panel);
  border: 1px solid var(--line);
  border-radius: var(--radius);
  padding: 12px 16px;
  box-shadow: var(--shadow);
  backdrop-filter: var(--blur);
  transition: border-color 0.15s, transform 0.15s;
}
.wx-card:hover {
  border-color: var(--accent);
  transform: translateY(-2px);
  text-decoration: none;
}
.wx-now {
  display: flex;
  align-items: center;
  gap: 10px;
}
.wx-icon {
  font-size: 30px;
  line-height: 1;
}
.wx-temp {
  font-size: 24px;
  font-weight: 800;
}
.wx-city {
  color: var(--text-dim);
  font-size: 13px;
  margin-left: 6px;
}
.wx-brief {
  font-size: 13.5px;
  color: var(--text-dim);
}
.wx-next {
  display: flex;
  gap: 12px;
  font-size: 12.5px;
  color: var(--text-dim);
  flex-wrap: wrap;
}
.wx-next span {
  white-space: nowrap;
}
.wx-more {
  font-size: 12.5px;
  color: var(--accent-strong);
  font-weight: 700;
}
</style>
