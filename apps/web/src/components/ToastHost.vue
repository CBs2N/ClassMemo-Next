<script setup>
import AppIcon from './AppIcon.vue'
import { useUiStore } from '../stores/ui'

const ui = useUiStore()
const ICON = { info: 'bell', ok: 'check', err: 'x' }
</script>

<template>
  <div class="toasts">
    <TransitionGroup name="t">
      <div v-for="t in ui.toasts" :key="t.id" class="toast" :class="t.kind" @click="ui.dismiss(t.id)">
        <AppIcon :name="ICON[t.kind] || 'bell'" :size="15" />
        <span>{{ t.text }}</span>
      </div>
    </TransitionGroup>
  </div>
</template>

<style scoped>
.toasts {
  position: fixed;
  right: 18px;
  bottom: 18px;
  z-index: 200;
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 8px;
  pointer-events: none;
}
.toast {
  pointer-events: auto;
  display: flex;
  align-items: center;
  gap: 8px;
  max-width: 340px;
  padding: 10px 14px;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel-solid);
  color: var(--text);
  box-shadow: var(--shadow-lg);
  font-size: 13.5px;
  cursor: pointer;
}
.toast.ok {
  border-color: var(--ok);
  color: var(--ok);
}
.toast.err {
  border-color: var(--danger);
  color: var(--danger);
}
.t-enter-active,
.t-leave-active {
  transition: all 0.22s ease;
}
.t-enter-from,
.t-leave-to {
  opacity: 0;
  transform: translateY(8px);
}
</style>
