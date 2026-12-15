<script setup>
// 学期进度小条：数据来自共享缓存的 /api/memo（term 字段）。
// term.configured=false（未设学期）或接口失败时整块不渲染。
import { onMounted, ref } from 'vue'
import { getMemo } from './homeData'

const term = ref(null)

onMounted(async () => {
  try {
    const memo = await getMemo()
    const t = memo && memo.term
    term.value = t && t.configured ? t : null
  } catch {
    term.value = null
  }
})
</script>

<template>
  <div v-if="term" class="term-line">
    <span>
      今天是 {{ term.academicYear }}学年第{{ term.week }}周第{{ term.weekDay }}天（合第{{ term.dayNo }}天）
      &nbsp;·&nbsp; 本学期共 {{ term.totalDays }} 天 · 进度 {{ term.progress }}%
    </span>
    <span class="term-bar"><span :style="{ width: term.progress + '%' }"></span></span>
  </div>
</template>

<style scoped>
.term-line {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-dim);
  display: flex;
  align-items: center;
  gap: 9px;
  flex-wrap: wrap;
}
.term-bar {
  display: inline-block;
  width: 86px;
  height: 7px;
  border-radius: 6px;
  background: var(--line);
  overflow: hidden;
  vertical-align: -1px;
}
.term-bar > span {
  display: block;
  height: 100%;
  border-radius: 6px;
  background: var(--accent-grad);
  transition: width 0.5s ease;
}
</style>
