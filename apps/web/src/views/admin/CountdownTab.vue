<script setup>
// 倒计时：主页上的一排「还有多少天」的小条，最多 10 个。
// 对应 legacy 的 CountdownTab。
import { ref, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

const enabled = ref(false)
const items = ref([]) // [{label, date}]
const msg = ref('')
const loading = ref(true)
const loaded = ref(false)
const saving = ref(false)

async function load() {
  loading.value = true
  try {
    const r = await api.get('/api/countdown')
    enabled.value = !!r.enabled
    items.value = (r.items || []).map((it) => ({
      label: it.label || '',
      date: it.date || '',
    }))
    loaded.value = true
  } catch (e) {
    loaded.value = false
    msg.value = e.message
  } finally {
    loading.value = false
  }
}
onMounted(load)

function addItem() {
  if (items.value.length >= 10) {
    msg.value = '倒计时最多 10 个'
    return
  }
  items.value.push({ label: '', date: '' })
}
function removeItem(i) {
  items.value.splice(i, 1)
}

async function save() {
  if (!loaded.value) {
    msg.value = '倒计时设置尚未读取成功，请重新进入后再保存'
    return
  }
  msg.value = ''
  // label 或 date 空的直接丢掉（服务端也这么丢，前端先过一遍少发点）
  const list = items.value
    .map((it) => ({ label: it.label.trim(), date: it.date }))
    .filter((it) => it.label && it.date)
  saving.value = true
  try {
    await api.put('/api/countdown', { enabled: enabled.value, items: list })
    msg.value = '✓ 已保存，主页即时生效'
    ui.toast('倒计时已保存')
    bumpSaved()
  } catch (e) {
    msg.value = e.message
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <div>
    <div class="section-title">倒计时</div>
    <div class="card form">
      <div class="tip">主页显示倒计时，当天显示「就是今天」，过后自动隐藏，最多 10 个。</div>
      <label class="switch">
        <input v-model="enabled" type="checkbox" />
        <span>启用倒计时显示</span>
      </label>

      <div v-if="loading" class="center">加载中…</div>
      <div v-else class="rows">
        <div v-for="(it, i) in items" :key="i" class="cd-row">
          <input
            v-model="it.label"
            class="input"
            maxlength="30"
            placeholder="名称，如：期末考试"
          />
          <input v-model="it.date" type="date" class="input date" />
          <button class="btn danger sm" @click="removeItem(i)">×</button>
        </div>
      </div>

      <button class="btn ghost wide" :disabled="items.length >= 10" @click="addItem">＋ 添加一项</button>
      <button class="btn primary wide" :disabled="saving || !loaded" @click="save">保存倒计时</button>
      <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
}

.form {
  max-width: 640px;
}

.tip {
  font-size: 12.5px;
  color: var(--text-dim);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  margin-bottom: 14px;
  line-height: 1.7;
}

.switch {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 15px;
  font-weight: 700;
  cursor: pointer;
  margin-bottom: 12px;
}

.switch input {
  width: 18px;
  height: 18px;
}

.rows {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-bottom: 10px;
}

.cd-row {
  display: flex;
  gap: 8px;
  align-items: center;
}

.cd-row .input {
  flex: 1;
}

.cd-row .date {
  flex: 0 0 170px;
}

.center {
  text-align: center;
  padding: 12px 0;
}

.btn.wide {
  width: 100%;
  margin-bottom: 10px;
}

.msg {
  margin-top: 4px;
  font-size: 13px;
  color: var(--danger);
}

.msg.ok {
  color: var(--ok);
}
</style>
