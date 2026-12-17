<script setup>
// 全站唯一布局：左侧固定侧边栏 + 右侧（顶栏 + 页面内容）。
import { onMounted, onBeforeUnmount } from 'vue'
import SidebarNav from '../components/SidebarNav.vue'
import TopBar from '../components/TopBar.vue'
import ConfirmHost from '../components/ConfirmHost.vue'
import WatchTabBar from '../components/WatchTabBar.vue'
import { useUiStore } from '../stores/ui'
import { useUnreadStore } from '../stores/unread'
import { WEB_VERSION } from '../version'
import { startUpdateCheck } from '../utils/updateCheck'

const ui = useUiStore()
const unread = useUnreadStore()
const version = WEB_VERSION

let timer = null
let stopUpdateCheck = null
const onVisible = () => document.visibilityState === 'visible' && unread.refresh()
const pollUnread = () => document.visibilityState === 'visible' && unread.refresh()

onMounted(() => {
  unread.refresh()
  timer = setInterval(pollUnread, 30000)
  document.addEventListener('visibilitychange', onVisible)
  // 发版后自动发现新入口并刷新，省得全班手动 Ctrl+F5
  stopUpdateCheck = startUpdateCheck({
    onNewVersion: () => {
      ui.toast('平台有更新，正在刷新到最新版本…', 'info')
      setTimeout(() => window.location.reload(), 1500)
    },
  })
})
onBeforeUnmount(() => {
  clearInterval(timer)
  if (stopUpdateCheck) stopUpdateCheck()
  document.removeEventListener('visibilitychange', onVisible)
})
</script>

<template>
  <div class="app-shell">
    <aside class="sidebar" :class="{ open: ui.sidebarOpen }">
      <div class="brand">
        <div class="brand-text">
          <strong>{{ ui.classTitle || '我的班级' }}</strong>
          <small>班级门户</small>
        </div>
      </div>
      <SidebarNav @navigate="ui.sidebarOpen = false" />
      <div class="side-foot">
        <RouterLink to="/finance" class="foot-link">💰 收支 · 赞助</RouterLink>
        <span class="foot-ver">{{ version }}</span>
      </div>
    </aside>

    <div
      v-if="ui.sidebarOpen"
      class="sidebar-mask"
      @click="ui.sidebarOpen = false"
    ></div>

    <div class="main">
      <TopBar />
      <div class="page">
        <router-view />
      </div>
    </div>

    <WatchTabBar />
    <ConfirmHost />
  </div>
</template>

<style scoped>
.app-shell {
  display: flex;
  min-height: 100vh;
}
.sidebar {
  width: var(--sidebar-w);
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 16px 12px;
  position: sticky;
  top: 0;
  height: 100vh;
  overflow-y: auto;
  border-right: 1px solid var(--line);
  background: var(--sidebar-bg);
}
.brand {
  padding: 8px 10px 16px;
}
.brand-text {
  display: flex;
  flex-direction: column;
  line-height: 1.3;
  text-align: left;
}
.brand-text strong {
  font-size: 15.5px;
}
.brand-text small {
  color: var(--text-dim);
}
.side-foot {
  margin-top: auto;
  padding: 14px 10px 6px;
  border-top: 1px solid var(--line);
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12.5px;
}
.foot-link {
  color: var(--text-dim);
}
.foot-link:hover {
  color: var(--accent-strong);
}
.foot-ver {
  color: var(--text-dim);
  opacity: 0.7;
}
.main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
}
.page {
  flex: 1;
  width: 100%;
  max-width: var(--page-max);
  margin: 0 auto;
  padding: 22px 24px 48px;
}
/* 顶栏来自编译后的运行时组件；父级只补布局兜底，不覆盖头像与按钮的主题样式 */
:deep(.topbar) {
  height: 58px;
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 0 20px;
  border-bottom: 1px solid var(--line);
  background: var(--topbar-bg);
  position: sticky;
  top: 0;
  z-index: 40;
}
:deep(.topbar .title) {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
  white-space: nowrap;
}
:deep(.topbar .spacer) { flex: 1; }
:deep(.topbar .menu) { display: none; }
.sidebar-mask {
  display: none;
}
@media (max-width: 900px) {
  .sidebar {
    position: fixed;
    left: 0;
    top: 0;
    z-index: 60;
    transform: translateX(-100%);
    transition: transform 0.22s ease;
    background: var(--panel-solid);
  }
  .sidebar.open {
    transform: none;
  }
  .sidebar-mask {
    display: block;
    position: fixed;
    inset: 0;
    z-index: 55;
    background: rgba(0, 0, 0, 0.45);
  }
  .page {
    padding: 16px 14px 40px;
  }
  :deep(.topbar) {
    gap: 8px;
    padding: 0 12px;
  }
  :deep(.topbar .menu) { display: grid; }
  :deep(.topbar .who) { display: none; }
}
</style>
