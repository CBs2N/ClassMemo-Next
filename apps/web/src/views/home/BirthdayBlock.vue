<script setup>
// 生日块：只在今天确实有人过生日时出现（没人/接口失败整块隐藏）。
// 祝福接龙：列表里自己的那条高亮并显示「我」；送祝福/更新 POST /api/birthday/wish（≤60 字）、撤回 DELETE。
// 自己过生日不说「今天是某某的生日」，直接说「今天是你生日」。
import { computed, onMounted, ref } from 'vue'
import { api } from '../../api/client'
import { useAuthStore } from '../../stores/auth'
import { useUiStore } from '../../stores/ui'

const auth = useAuthStore()
const ui = useUiStore()

const data = ref(null) // /api/birthday 结果；null = 不显示
const input = ref('')
const busy = ref(false)

async function load() {
  try {
    const d = await api.get('/api/birthday')
    if (d && (d.people || []).length) {
      data.value = d
      input.value = (d.mine && d.mine.text) || ''
    } else {
      data.value = null
    }
  } catch {
    data.value = null
  }
}
onMounted(load)

// 自己的名字（用于「今天是 XX 和你的生日」这句话）
function myName() {
  const u = auth.user
  return (u && (u.nickname || u.displayName)) || ''
}

const head = computed(() => {
  const d = data.value
  if (!d) return { self: false, others: '' }
  const names = d.people.map((p) => p.name)
  const self = d.people.some((p) => p.isSelf)
  if (self) {
    const others = names.filter((n) => n !== myName()).join('、')
    return { self: true, solo: names.length === 1, others }
  }
  return { self: false, solo: false, who: names.join('、') }
})

async function submit() {
  const text = input.value.trim()
  if (!text) {
    ui.toast('先写点什么再发吧', 'info')
    return
  }
  busy.value = true
  try {
    await api.post('/api/birthday/wish', { text })
    ui.toast('祝福已送出 🎂', 'ok')
    await load()
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    busy.value = false
  }
}

async function remove() {
  busy.value = true
  try {
    await api.del('/api/birthday/wish')
    await load()
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div v-if="data" class="bd-box">
    <div class="bd-title">🎂 生日快乐</div>
    <div class="bd-head">
      <span v-for="(p, i) in data.people" :key="i" class="bd-cake" :title="p.name">🎂</span>
      <div class="bd-who">
        <template v-if="head.self && head.solo">🎉 今天是你生日，生日快乐！</template>
        <template v-else-if="head.self">🎉 今天是{{ head.others }}和你的生日！</template>
        <template v-else>🎉 今天是<b>{{ head.who }}</b>的生日！</template>
      </div>
    </div>

    <div class="bd-list">
        <div v-if="!data.wishes || !data.wishes.length" class="bd-empty">还没有祝福</div>
      <div v-for="(wd, i) in data.wishes || []" :key="wd.id" class="bd-wish" :class="{ mine: wd.mine }">
        <span class="bd-idx">{{ i + 1 }}</span>
        <span class="bd-line"><b>{{ wd.mine ? '我' : wd.name }}</b>：<span class="bd-text">{{ wd.text }}</span></span>
      </div>
    </div>

    <div class="bd-form">
      <input
        v-model="input"
        class="input"
        maxlength="60"
        :placeholder="data.mine ? '修改我的祝福…' : '写句祝福，接在下面…'"
        @keydown.enter.prevent="submit"
      />
      <button class="btn primary" :disabled="busy" @click="submit">{{ data.mine ? '更新' : '送祝福' }}</button>
      <button v-if="data.mine" class="btn ghost" :disabled="busy" title="撤回我的祝福" @click="remove">撤回</button>
    </div>
  </div>
</template>

<style scoped>
.bd-box {
  background: var(--panel-solid);
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--danger) 10%, var(--panel-solid)),
    color-mix(in srgb, var(--warn) 12%, var(--panel-solid))
  );
  border: 1px solid var(--line);
  border: 1px solid color-mix(in srgb, var(--danger) 40%, var(--line));
  border-radius: var(--radius);
  padding: 13px 16px;
  box-shadow: var(--shadow);
}
/* 标题放在组件里：没人过生日时整块（含标题）都不渲染 */
.bd-title {
  font-size: 17px;
  font-weight: 800;
  margin: 0 0 10px;
  padding-left: 10px;
  border-left: 4px solid var(--accent);
}
.bd-head {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}
.bd-cake {
  font-size: 22px;
  line-height: 1;
  animation: bdBounce 1.6s ease-in-out infinite;
}
.bd-cake:nth-child(2) {
  animation-delay: 0.2s;
}
.bd-cake:nth-child(3) {
  animation-delay: 0.4s;
}
@keyframes bdBounce {
  0%,
  60%,
  100% {
    transform: translateY(0);
  }
  30% {
    transform: translateY(-5px);
  }
}
.bd-who {
  font-size: 16px;
  font-weight: 800;
  color: var(--danger);
}
.bd-list {
  margin-top: 10px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.bd-wish {
  font-size: 13.5px;
  line-height: 1.7;
  color: var(--text);
  display: flex;
  gap: 7px;
  align-items: baseline;
}
.bd-idx {
  flex: none;
  width: 18px;
  height: 18px;
  border-radius: 50%;
  font-size: 11px;
  font-weight: 800;
  background: var(--active-bg);
  background: color-mix(in srgb, var(--danger) 20%, transparent);
  color: var(--danger);
  display: inline-flex;
  align-items: center;
  justify-content: center;
}
.bd-wish.mine .bd-text {
  font-weight: 700;
}
.bd-empty {
  font-size: 13px;
  color: var(--text-dim);
}
.bd-form {
  display: flex;
  gap: 8px;
  margin-top: 11px;
  flex-wrap: wrap;
}
.bd-form .input {
  flex: 1;
  min-width: 160px;
}
@media (prefers-reduced-motion: reduce) {
  .bd-cake {
    animation: none;
  }
}
</style>
