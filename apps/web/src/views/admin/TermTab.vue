<script setup>
// 学期设置：学年标签 + 开学日 + 学年最后一天。主页据此算周次与进度。
// 对应 legacy 的 TermTab。
import { ref, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

const academicYear = ref('')
const termStart = ref('')
const termEnd = ref('')
const loaded = ref(false)
const msg = ref('')
const saving = ref(false)

async function load() {
  try {
    const r = await api.get('/api/term')
    academicYear.value = r.academicYear || ''
    termStart.value = r.termStart || ''
    termEnd.value = r.termEnd || ''
    loaded.value = true
  } catch (e) {
    loaded.value = false
    ui.toast(e.message, 'err')
  }
}
onMounted(load)

async function save() {
  if (!loaded.value) {
    msg.value = '学期设置尚未读取成功，请重新进入后再保存'
    return
  }
  msg.value = ''
  const year = academicYear.value.trim()
  if (!year || !termStart.value || !termEnd.value) {
    msg.value = '请完整填写学年与起止日期'
    return
  }
  saving.value = true
  try {
    await api.put('/api/term', {
      academicYear: year,
      termStart: termStart.value,
      termEnd: termEnd.value,
    })
    msg.value = '✓ 已保存，主页学期信息已生效'
    ui.toast('学期设置已保存')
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
    <div class="section-title">学期</div>
    <div class="card form">
      <div class="tip">设置学年与学期起止，主页据此显示周次与进度；开学日为第 1 周第 1 天。</div>
      <div class="field">
        <label>学年标签</label>
        <input v-model="academicYear" class="input" placeholder="如：2026" />
      </div>
      <div class="field">
        <label>开学日（第1周第1天）</label>
        <input v-model="termStart" type="date" class="input" />
      </div>
      <div class="field">
        <label>学年最后一天</label>
        <input v-model="termEnd" type="date" class="input" />
      </div>
      <button class="btn primary wide" :disabled="saving || !loaded" @click="save">保存学期设置</button>
      <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 16px;
}

.form {
  max-width: 480px;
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

.field {
  margin-bottom: 12px;
}

.btn.wide {
  width: 100%;
}

.msg {
  margin-top: 10px;
  font-size: 13px;
  color: var(--danger);
}

.msg.ok {
  color: var(--ok);
}
</style>
