<script setup>
// 手表模式底部快捷栏：仅在手表宽度（≤359px）显示。
// 手表上没有 hover、顶部区域又窄，把最常用的 5 个入口固定到底部；
// 其余页面仍从顶栏菜单打开侧边抽屉。
import { useRoute } from 'vue-router'
import AppIcon from './AppIcon.vue'
import { useUnreadStore } from '../stores/unread'

const route = useRoute()
const unread = useUnreadStore()

const TABS = [
  { to: '/', icon: 'home', label: '首页' },
  { to: '/memo', icon: 'book', label: '作业' },
  { to: '/timetable', icon: 'calendar', label: '课表' },
  { to: '/messages', icon: 'chat', label: '消息', badge: 'dm' },
  { to: '/me', icon: 'user', label: '我的' },
]

function badgeOf(tab) {
  return tab.badge === 'dm' ? unread.dm : 0
}
</script>

<template>
  <nav class="watch-tabbar" aria-label="快捷导航">
    <RouterLink
      v-for="tab in TABS"
      :key="tab.to"
      :to="tab.to"
      class="watch-tab"
      :class="{ active: route.path === tab.to }"
    >
      <span class="watch-tab-ico">
        <AppIcon :name="tab.icon" :size="19" />
        <span v-if="badgeOf(tab) > 0" class="watch-tab-dot">{{ badgeOf(tab) > 9 ? '9+' : badgeOf(tab) }}</span>
      </span>
      <span class="watch-tab-label">{{ tab.label }}</span>
    </RouterLink>
  </nav>
</template>

<style scoped>
/* stylelint-disable media-feature-range-notation -- 手表旧 WebView 不认 range 语法 */

/* 桌面 / 手机 / 平板一律不显示，只有手表断点才出现 */
.watch-tabbar {
  display: none;
}

@media (max-width: 359px) {
  .watch-tabbar {
    position: fixed;
    right: 0;
    bottom: 0;
    left: 0;
    z-index: 45;
    display: flex;
    align-items: stretch;
    height: calc(52px + env(safe-area-inset-bottom, 0));
    padding: 0 env(safe-area-inset-right, 0) env(safe-area-inset-bottom, 0)
      env(safe-area-inset-left, 0);
    background: var(--watch-surface, var(--panel-solid));
    border-top: 1px solid var(--line);
    box-shadow: 0 -2px 10px rgb(16 24 40 / 8%);
  }

  .watch-tab {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 2px;
    color: var(--text-dim);
    text-decoration: none;
    font-size: 11px;
    line-height: 1.2;
    -webkit-tap-highlight-color: transparent;
  }

  .watch-tab:hover {
    text-decoration: none;
  }

  .watch-tab.active {
    color: var(--accent-strong);
    font-weight: 700;
  }

  .watch-tab-ico {
    position: relative;
    display: grid;
    place-items: center;
    width: 28px;
    height: 24px;
    border-radius: 8px;
  }

  .watch-tab.active .watch-tab-ico {
    background: var(--active-bg);
  }

  .watch-tab-label {
    max-width: 100%;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .watch-tab-dot {
    position: absolute;
    top: -2px;
    right: -4px;
    min-width: 14px;
    height: 14px;
    padding: 0 3px;
    border-radius: 7px;
    background: var(--danger);
    color: #fff;
    font-size: 9px;
    font-weight: 700;
    line-height: 14px;
    text-align: center;
  }
}
</style>
