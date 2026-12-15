<script setup>
// 全局确认框：由 ui.confirm() 驱动，页面不需要自己搭弹窗。
import { nextTick, ref, watch } from 'vue'
import { useUiStore } from '../stores/ui'

const ui = useUiStore()
const okBtn = ref(null)

watch(
  () => ui.confirmState,
  async (s) => {
    if (s) {
      await nextTick()
      okBtn.value?.focus()
    }
  },
)

function onKey(e) {
  if (!ui.confirmState) return
  if (e.key === 'Escape') ui.resolveConfirm(false)
  // Enter 只认「确定」按钮：焦点在取消按钮时走原生 click，不能被这里抢成"确定"
  if (e.key === 'Enter' && (document.activeElement === okBtn.value || e.target === okBtn.value)) {
    e.preventDefault()
    ui.resolveConfirm(true)
  }
}
</script>

<template>
  <Teleport to="body">
    <div v-if="ui.confirmState" class="mask" @keydown="onKey">
      <div class="box">
        <p class="text">{{ ui.confirmState.text }}</p>
        <div class="btns">
          <button class="btn ghost" @click="ui.resolveConfirm(false)" @keydown.enter.stop>取消</button>
          <button
            ref="okBtn"
            class="btn"
            :class="ui.confirmState.danger ? 'danger' : 'primary'"
            @click="ui.resolveConfirm(true)"
          >
            确定
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  z-index: 300;
  display: grid;
  place-items: center;
  background: rgba(0, 0, 0, 0.5);
  backdrop-filter: blur(2px);
}
.box {
  width: min(400px, calc(100vw - 40px));
  padding: 22px;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel-solid);
  box-shadow: var(--shadow-lg);
}
.text {
  margin: 0 0 18px;
  font-size: 14.5px;
  white-space: pre-line;
}
.btns {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}
</style>
