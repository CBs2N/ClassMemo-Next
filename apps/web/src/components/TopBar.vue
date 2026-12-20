<script setup>
import { useRoute, useRouter } from 'vue-router'
import AppIcon from './AppIcon.vue'
import ThemeSwitcher from './ThemeSwitcher.vue'
import AvatarUploader from './AvatarUploader.vue'
import { useUiStore } from '../stores/ui'
import { useAuthStore } from '../stores/auth'

const route = useRoute()
const router = useRouter()
const ui = useUiStore()
const auth = useAuthStore()

async function onLogout() {
  if (!(await ui.confirm('退出登录？'))) return
  try {
    await auth.logout()
  } catch (e) {
    ui.toast('退出失败，请重试。' + e.message, 'err')
    return
  }
  await router.replace({ name: 'login' })
}
</script>

<template>
  <header class="topbar">
    <button class="icon-btn menu" @click="ui.sidebarOpen = !ui.sidebarOpen">
      <AppIcon name="menu" :size="20" />
    </button>
    <h1 class="title">{{ route.meta.title || '班级门户' }}</h1>
    <div class="spacer"></div>
    <ThemeSwitcher />
    <div v-if="auth.user" class="user-chip" :title="auth.user.username">
      <AvatarUploader :size="26" round />
      <span class="who">
        {{ auth.user.displayName }}
        <em v-if="auth.user.position">{{ auth.user.position }}</em>
      </span>
    </div>
    <button class="icon-btn" title="退出登录" @click="onLogout">
      <AppIcon name="logout" :size="18" />
    </button>
  </header>
</template>

<style scoped>
.topbar {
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
.title {
  font-size: 16px;
  font-weight: 700;
  margin: 0;
  white-space: nowrap;
}
.spacer {
  flex: 1;
}
.icon-btn {
  display: grid;
  place-items: center;
  width: 34px;
  height: 34px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text);
  cursor: pointer;
}
.icon-btn:hover {
  background: var(--hover);
}
.menu {
  display: none;
}
.user-chip {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 4px 10px 4px 4px;
  border-radius: 999px;
  background: var(--hover);
}
.who {
  font-size: 13px;
}
.who em {
  font-style: normal;
  color: var(--text-dim);
  font-size: 12px;
  margin-left: 4px;
}
@media (max-width: 900px) {
  .menu {
    display: grid;
  }
  .who {
    display: none;
  }
}
</style>
