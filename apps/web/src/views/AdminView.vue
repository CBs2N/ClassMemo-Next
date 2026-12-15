<script setup>
// 后台管理页框架：tab 条 + 权限可见性矩阵 + URL ?tab= 同步。
// 每个标签页的具体逻辑在 ./admin/*.vue 子组件里，本文件只管切换与门控。
import { ref, computed, watch, provide } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useAuthStore } from '../stores/auth'
import UsersTab from './admin/UsersTab.vue'
import NoticeTab from './admin/NoticeTab.vue'
import HomeLayoutTab from './admin/HomeLayoutTab.vue'
import WeatherTab from './admin/WeatherTab.vue'
import CountdownTab from './admin/CountdownTab.vue'
import TermTab from './admin/TermTab.vue'
import HolidayTab from './admin/HolidayTab.vue'
import PushTab from './admin/PushTab.vue'
import AiTab from './admin/AiTab.vue'
import DmReportsTab from './admin/DmReportsTab.vue'
import LogsTab from './admin/LogsTab.vue'

const auth = useAuthStore()
const route = useRoute()
const router = useRouter()

// 可见性矩阵（严格按 inventory §3.16）：没权限的 tab 直接不渲染，不是禁用。
// 注意「电教委员」按职位判定（isElecAdmin），不是按等级。
// 后台管理整体只有超管（班主任 / 电教委员）能进 —— 普通用户和管理员连入口都看不到，
// 这里的 isSuper / isElecAdmin 是第二层保险。
const TAB_DEFS = [
  { key: 'users', label: '用户', comp: UsersTab, show: () => auth.isSuper },
  { key: 'notice', label: '公告', comp: NoticeTab, show: () => auth.isSuper },
  { key: 'home', label: '布局', comp: HomeLayoutTab, show: () => auth.isElecAdmin },
  { key: 'weather', label: '天气', comp: WeatherTab, show: () => auth.isElecAdmin },
  { key: 'countdown', label: '倒计时', comp: CountdownTab, show: () => auth.isSuper },
  { key: 'term', label: '学期', comp: TermTab, show: () => auth.isSuper },
  { key: 'holiday', label: '假期', comp: HolidayTab, show: () => auth.isSuper },
  { key: 'push', label: '推送', comp: PushTab, show: () => auth.isSuper },
  { key: 'ai', label: 'AI', comp: AiTab, show: () => auth.isElecAdmin },
  { key: 'dm', label: '举报', comp: DmReportsTab, show: () => auth.isElecAdmin },
  // 操作日志：电教委员全功能；班主任进来看到「维护中」
  { key: 'logs', label: '日志', comp: LogsTab, show: () => auth.isSuper },
]

const visibleTabs = computed(() => TAB_DEFS.filter((t) => t.show()))

// 旧版支持从主页 #term 锚点直达学期设置：无 ?tab= 时按 hash 解析
function resolveTab() {
  const names = visibleTabs.value.map((t) => t.key)
  const q = String(route.query.tab || '')
  if (names.includes(q)) return q
  if (route.hash === '#term' && names.includes('term')) return 'term'
  return names[0] || ''
}

const active = ref(resolveTab())
function setTab(key) {
  if (key === active.value) return
  active.value = key
  router.replace({ query: { ...route.query, tab: key }, hash: '' })
}

watch(
  () => [route.query.tab, route.hash, visibleTabs.value.length],
  () => {
    const next = resolveTab()
    if (next !== active.value) active.value = next
  }
)

// 首次进入没带 tab 参数时，把解析结果写回 URL（方便分享/刷新保持）
if (!route.query.tab && active.value) {
  router.replace({ query: { ...route.query, tab: active.value }, hash: '' })
}

const activeDef = computed(() => TAB_DEFS.find((t) => t.key === active.value) || null)

// 旧版：每次保存类操作后电教委员自动刷新日志。
// 这里用 provide 的计数器解耦：各 tab 保存成功后 bump，日志 tab 挂载时 watch。
const savedTick = ref(0)
provide('adminSavedTick', savedTick)
provide('adminBumpSaved', () => {
  savedTick.value++
})
</script>

<template>
  <div class="admin">
    <div class="page-head">
      <h2>后台</h2>
    </div>

    <div v-if="!visibleTabs.length" class="card empty">权限不足，仅管理员可访问。</div>

    <template v-else>
      <div class="tabs">
        <button
          v-for="t in visibleTabs"
          :key="t.key"
          class="tab"
          :class="{ active: t.key === active }"
          @click="setTab(t.key)"
        >
          {{ t.label }}
        </button>
      </div>
      <component :is="activeDef.comp" :key="activeDef.key" />
    </template>
  </div>
</template>

<style scoped>
.tabs {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  margin-bottom: 16px;
  border-bottom: 1px solid var(--line);
  padding-bottom: 0;
}
.tab {
  border: 1px solid var(--line);
  border-bottom: none;
  background: var(--panel);
  color: var(--text-dim);
  padding: 7px 14px;
  border-radius: 10px 10px 0 0;
  cursor: pointer;
  font-size: 13.5px;
  font-family: inherit;
  margin-bottom: -1px;
}
.tab:hover {
  color: var(--text);
}
.tab.active {
  color: var(--accent-strong);
  background: var(--active-bg);
  font-weight: 700;
}
</style>
