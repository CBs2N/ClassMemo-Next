<script setup>
// 「默认显示」管理面板（管理员及以上）：
// 从今天起连续 N 天默认显示指定日期的作业，过期自动恢复默认规则（8 点前昨天 / 8 点后今天）。
// 口径对齐旧版 MemoView 里的 OverridePanel。
import { ref, computed, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const emit = defineEmits(['close', 'changed'])
const ui = useUiStore()

const date = ref('') // 默认显示哪一天
const days = ref(1) // 生效天数（含今天；1 = 仅今天）
const msg = ref('')
const kind = ref('info') // info | err
const busy = ref(false)

/** 生效范围提示：从今天起连续 N 天 */
const rangeText = computed(() => {
  const n = Math.max(1, Math.min(60, Number(days.value) || 1))
  const today = new Date()
  today.setHours(0, 0, 0, 0)
  const last = new Date(today.getTime() + (n - 1) * 86400000)
  const fmt = (d) => `${d.getMonth() + 1} 月 ${d.getDate()} 日`
  return n <= 1 ? `生效范围：只有今天（${fmt(today)}）` : `生效范围：${fmt(today)} ~ ${fmt(last)}，共 ${n} 天`
})

async function load() {
  try {
    const r = await api.get('/api/override')
    days.value = r.active && r.days ? r.days : 1
    if (r.active && r.overrideMemoDate) {
      date.value = r.overrideMemoDate
      msg.value = `当前已设置：${r.from} ~ ${r.to}（共 ${r.days} 天）默认显示 ${r.overrideMemoDate}`
    } else {
      date.value = ''
      msg.value = '当前未设置，按默认规则显示（8 点前昨天 / 8 点后今天）。'
    }
    kind.value = 'info'
  } catch (e) {
    msg.value = e.message
    kind.value = 'err'
  }
}

async function save() {
  if (!date.value) {
    msg.value = '请先选择日期'
    kind.value = 'err'
    return
  }
  const n = Math.max(1, Math.min(60, Number(days.value) || 1))
  busy.value = true
  try {
    const r = await api.put('/api/override', { date: date.value, days: n })
    msg.value = `✓ 已设置：${r.from} ~ ${r.to}（共 ${r.days} 天）默认显示 ${date.value} 的作业，过期自动恢复默认规则。`
    kind.value = 'info'
    ui.toast(n > 1 ? `已设置连续 ${n} 天` : '已设为今日默认显示', 'ok')
    emit('changed')
  } catch (e) {
    msg.value = e.message
    kind.value = 'err'
  } finally {
    busy.value = false
  }
}

async function clear() {
  const ok = await ui.confirm('确定清除默认显示设置吗？将恢复默认规则（8 点前昨天 / 8 点后今天）。')
  if (!ok) return
  busy.value = true
  try {
    await api.put('/api/override', { date: null })
    date.value = ''
    days.value = 1
    msg.value = '已清除，恢复默认规则。'
    kind.value = 'info'
    ui.toast('已清除默认显示', 'ok')
    emit('changed')
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    busy.value = false
  }
}

onMounted(load)
</script>

<template>
  <div class="panel card">
    <div class="head">
      <b>📌 默认显示管理</b>
      <button class="btn ghost sm" @click="emit('close')">✕ 关闭</button>
    </div>
    <div class="tip">从今天起连续 N 天默认显示指定日期；过期恢复默认规则（8 点前昨天 / 8 点后今天）。</div>
    <div class="field">
      <label>默认显示日期</label>
      <input v-model="date" type="date" class="input" />
    </div>
    <div class="field">
      <label>生效天数（含今天；1 = 仅今天）</label>
      <input v-model.number="days" type="number" class="input" min="1" max="60" />
    </div>
    <div class="preview">{{ rangeText }}</div>
    <div class="row">
      <button class="btn primary" style="flex: 1" :disabled="busy" @click="save">保存</button>
      <button class="btn ghost" style="flex: 1" :disabled="busy" @click="clear">清除</button>
    </div>
    <div v-if="msg" class="msg" :class="kind">{{ msg }}</div>
  </div>
</template>

<style scoped>
.panel {
  margin-bottom: 16px;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
}

.tip {
  font-size: 13px;
  line-height: 1.7;
  color: var(--text-dim);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  margin-bottom: 12px;
}

.field {
  margin-bottom: 10px;
}

.preview {
  font-size: 12.5px;
  color: var(--text-dim);
  margin: -4px 0 10px;
}

.msg {
  margin-top: 10px;
  font-size: 13px;
  border-radius: var(--radius-sm);
  padding: 9px 12px;
  line-height: 1.6;
}

.msg.info {
  background: var(--hover);
  color: var(--text);
  border: 1px solid var(--line);
}

.msg.err {
  background: color-mix(in srgb, var(--danger) 10%, transparent);
  color: var(--danger);
  border: 1px solid var(--danger);
}
</style>
