<script setup>
// 图片灯箱：黑遮罩铺满、图片居中，点任意处关闭（Esc 由 HomeView 统一处理）。
defineProps({
  modelValue: { type: Boolean, default: false },
  src: { type: String, default: '' },
  name: { type: String, default: '' },
})
const emit = defineEmits(['update:modelValue'])
</script>

<template>
  <Teleport to="body">
    <div v-if="modelValue" class="lb" @click="emit('update:modelValue', false)">
      <img :src="src" :alt="name" @click.stop="emit('update:modelValue', false)" />
      <div v-if="name" class="lb-name">{{ name }}</div>
    </div>
  </Teleport>
</template>

<style scoped>
.lb {
  position: fixed;
  inset: 0;
  z-index: 300;
  background: rgba(0, 0, 0, 0.86);
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  padding: 24px;
  cursor: zoom-out;
}
.lb img {
  max-width: 92vw;
  max-height: 84vh;
  object-fit: contain;
  border-radius: 8px;
}
.lb-name {
  color: rgba(255, 255, 255, 0.75);
  font-size: 13px;
  word-break: break-all;
}
</style>
