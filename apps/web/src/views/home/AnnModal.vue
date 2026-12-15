<script setup>
// 公告专用弹窗壳：结构与 BaseModal 一致，但按级别整框描边——
// 紧急公告加红描边 + 呼吸光，和普通通知一眼能分开（BaseModal 无法从外部改描边，故在本页目录自建）。
defineProps({
  modelValue: { type: Boolean, default: false },
  title: { type: String, default: '' },
  level: { type: String, default: 'normal' }, // normal | important | urgent
  width: { type: String, default: '640px' },
})
const emit = defineEmits(['update:modelValue'])
</script>

<template>
  <Teleport to="body">
    <div v-if="modelValue" class="mask" @click.self="emit('update:modelValue', false)">
      <div class="box" :class="'lv-' + level" :style="{ width: `min(${width}, calc(100vw - 32px))` }">
        <div class="head">
          <h3>{{ title }}</h3>
          <button class="x" title="关闭" @click="emit('update:modelValue', false)">✕</button>
        </div>
        <div class="body"><slot /></div>
        <div v-if="$slots.footer" class="foot"><slot name="footer" /></div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  z-index: 250;
  display: grid;
  place-items: center;
  background: rgba(0, 0, 0, 0.5);
  backdrop-filter: blur(2px);
  padding: 16px;
}
.box {
  max-height: 86vh;
  display: flex;
  flex-direction: column;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel-solid);
  box-shadow: var(--shadow-lg);
  animation: fadeUp 0.3s ease both;
  overflow: hidden;
}
.box.lv-important {
  border: 2px solid var(--warn);
}
.box.lv-urgent {
  border: 2px solid var(--danger);
  animation: fadeUp 0.3s ease both, urgentPulse 2.2s ease-in-out infinite;
}
.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 14px 18px;
  border-bottom: 1px solid var(--line);
}
.head h3 {
  margin: 0;
  font-size: 16px;
  line-height: 1.4;
}
.x {
  border: none;
  background: transparent;
  color: var(--text-dim);
  cursor: pointer;
  font-size: 14px;
  padding: 4px;
  flex-shrink: 0;
}
.x:hover {
  color: var(--text);
}
.body {
  padding: 16px 18px;
  overflow-y: auto;
}
.foot {
  padding: 12px 18px;
  border-top: 1px solid var(--line);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}
@keyframes fadeUp {
  from {
    opacity: 0;
    transform: translateY(10px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@keyframes urgentPulse {
  0%,
  100% {
    box-shadow: var(--shadow-lg), 0 0 0 0 color-mix(in srgb, var(--danger) 34%, transparent);
  }
  50% {
    box-shadow: var(--shadow-lg), 0 0 0 6px color-mix(in srgb, var(--danger) 16%, transparent);
  }
}
@media (prefers-reduced-motion: reduce) {
  .box.lv-urgent {
    animation: none;
  }
}
</style>
