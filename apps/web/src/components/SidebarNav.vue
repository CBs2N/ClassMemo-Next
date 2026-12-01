<script setup>
// 只渲染 nav.js 这一份配置；条目可见性由 show(auth) 决定，分组空则整组隐藏。
import { useRouter, useRoute } from 'vue-router'
import AppIcon from './AppIcon.vue'
import { NAV_GROUPS, NAV_HOME } from '../nav'
import { useAuthStore } from '../stores/auth'
import { useUnreadStore } from '../stores/unread'

const emit = defineEmits(['navigate'])
const router = useRouter()
const route = useRoute()
const auth = useAuthStore()
const unread = useUnreadStore()

function visible(item) {
  return !item.show || item.show(auth)
}
function badgeOf(item) {
  return item.badge === 'dm' ? unread.dm : 0
}
</script>

<template>
  <nav class="nav">
    <RouterLink
      :to="NAV_HOME.to"
      class="nav-item"
      :class="{ active: route.path === NAV_HOME.to }"
      @click="emit('navigate')"
    >
      <AppIcon :name="NAV_HOME.icon" :size="17" />
      <span class="nav-label">{{ NAV_HOME.label }}</span>
    </RouterLink>
    <template v-for="group in NAV_GROUPS" :key="group.label">
      <template v-if="!group.show || group.show(auth)">
        <div class="group-label">{{ group.label }}</div>
        <RouterLink
          v-for="item in group.items.filter(visible)"
          :key="item.to"
          :to="item.to"
          class="nav-item"
          :class="{ active: route.path === item.to }"
          @click="emit('navigate')"
        >
          <AppIcon :name="item.icon" :size="17" />
          <span class="nav-label">{{ item.label }}</span>
          <span v-if="badgeOf(item) > 0" class="dot">{{ badgeOf(item) > 99 ? '99+' : badgeOf(item) }}</span>
        </RouterLink>
      </template>
    </template>
  </nav>
</template>

<style scoped>
.nav {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.group-label {
  font-size: 11px;
  letter-spacing: 0.08em;
  color: var(--text-dim);
  padding: 12px 10px 4px;
  text-transform: uppercase;
}
.nav-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px 10px;
  border-radius: var(--radius-sm);
  color: var(--text);
  text-decoration: none;
  font-size: 14px;
  position: relative;
  transition: background 0.15s ease;
}
.nav-item:hover {
  background: var(--hover);
}
.nav-item.active {
  background: var(--active-bg);
  color: var(--accent-strong);
  font-weight: 600;
}
.nav-label {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}
.dot {
  min-width: 18px;
  height: 18px;
  padding: 0 5px;
  border-radius: 9px;
  background: var(--danger);
  color: #fff;
  font-size: 11px;
  font-weight: 700;
  display: grid;
  place-items: center;
}
</style>
