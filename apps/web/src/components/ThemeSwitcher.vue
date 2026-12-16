<script setup>
// 主题切换：顶栏的调色板图标，点开一列主题，选完即换。
// 主题定义在 stores/ui.js（THEMES），换完写回 localStorage['memo-theme']。
import { ref } from 'vue'
import AppIcon from './AppIcon.vue'
import { THEMES, useUiStore } from '../stores/ui'

const ui = useUiStore()
const open = ref(false)

function choose(key) {
  ui.setTheme(key)
  open.value = false
}
</script>

<template>
  <div class="wrap">
    <button class="icon-btn" title="切换主题" @click="open = !open">
      <AppIcon name="palette" :size="18" />
    </button>
    <div v-if="open" class="mask" @click="open = false"></div>
    <div v-if="open" class="panel">
      <div class="head">界面主题</div>
      <button
        v-for="t in THEMES"
        :key="t.key"
        class="opt"
        :class="{ on: ui.theme === t.key }"
        :title="t.desc"
        @click="choose(t.key)"
      >
        <span class="swatch" :class="'sw-' + t.key"></span>
        <span class="name">{{ t.name }}</span>
        <span v-if="ui.theme === t.key" class="tick">✓</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.wrap {
  position: relative;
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

.mask {
  position: fixed;
  inset: 0;
  z-index: 70;
}

.panel {
  position: absolute;
  right: 0;
  top: 40px;
  z-index: 71;
  width: 230px;
  padding: 8px;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel-solid);
  box-shadow: var(--shadow-lg);
}

.head {
  font-size: 12px;
  color: var(--text-dim);
  padding: 4px 8px 8px;
}

.opt {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 8px;
  border: none;
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text);
  cursor: pointer;
  text-align: left;
}

.opt:hover {
  background: var(--hover);
}

.opt.on {
  background: var(--active-bg);
}

.swatch {
  width: 30px;
  height: 30px;
  border-radius: 8px;
  flex-shrink: 0;
  border: 1px solid var(--line);
  box-shadow: inset 0 1px #ffffff40;
}

.sw-glass {
  background: linear-gradient(135deg, #dfe6f8 55%, #4f5dff 55%);
}

.sw-frost {
  background: linear-gradient(135deg, #eef4ff 55%, #2dd4bf 55%);
}

.sw-flat {
  background: linear-gradient(135deg, #f5f6f8 55%, #2563eb 55%);
}

.sw-paper {
  background: linear-gradient(135deg, #faf7f2 55%, #c0562f 55%);
}

.sw-night {
  background: linear-gradient(135deg, #101318 55%, #6ea8fe 55%);
}

.sw-darknet {
  background: linear-gradient(135deg, #050a08 55%, #2bff88 55%);
}

.name {
  flex: 1;
  font-size: 13.5px;
}

.tick {
  color: var(--accent-strong);
  font-weight: 700;
}
</style>
