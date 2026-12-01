<script setup>
// 通用弹窗：v-model 控制开关，default 插槽放内容，footer 插槽放按钮。
defineProps({
  modelValue: { type: Boolean, default: false },
  title: { type: String, default: '' },
  width: { type: String, default: '560px' },
})
const emit = defineEmits(['update:modelValue'])
</script>

<template>
  <Teleport to="body">
    <div v-if="modelValue" class="mask" @click.self="emit('update:modelValue', false)">
      <div class="box" :style="{ width: `min(${width}, calc(100vw - 32px))` }">
        <div class="head">
          <h3>{{ title }}</h3>
          <button class="x" @click="emit('update:modelValue', false)">✕</button>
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
}
.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 14px 18px;
  border-bottom: 1px solid var(--line);
}
.head h3 {
  margin: 0;
  font-size: 15px;
}
.x {
  border: none;
  background: transparent;
  color: var(--text-dim);
  cursor: pointer;
  font-size: 14px;
  padding: 4px;
}
.x:hover {
  color: var(--text);
}
.body {
  padding: 18px;
  overflow-y: auto;
}
.foot {
  padding: 12px 18px;
  border-top: 1px solid var(--line);
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}
</style>
