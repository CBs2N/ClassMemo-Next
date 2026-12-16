<script setup>
// 「＋长作业」新增浮层（管理员及以上，从学科详情内打开）。
// 刻意做成独立浮层（z-index 高于学科详情模态）：关掉详情框还能继续填长作业。
import { ref, watch, nextTick } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const props = defineProps({
  open: { type: Boolean, default: false },
  subjects: { type: Array, default: () => [] },
  todayDate: { type: String, default: '' },
  preselect: { type: String, default: '' }, // 从哪个学科详情打开
})
const emit = defineEmits(['close', 'added'])
const ui = useUiStore()

const subject = ref('')
const content = ref('')
const due = ref('')
const msg = ref('')
const saving = ref(false)
const subjectEl = ref(null)

watch(
  () => props.open,
  (v) => {
    if (!v) return
    content.value = ''
    subject.value = props.subjects.includes(props.preselect) ? props.preselect : props.subjects[0] || ''
    due.value = props.todayDate
    msg.value = ''
    nextTick(() => subjectEl.value && subjectEl.value.focus())
  }
)

async function save() {
  if (saving.value) return
  msg.value = ''
  if (!content.value.trim()) {
    msg.value = '作业内容不能为空'
    return
  }
  if (!due.value || due.value < props.todayDate) {
    msg.value = '请选择今天或以后的截止日期'
    return
  }
  saving.value = true
  try {
    await api.post('/api/long-homeworks', { subject: subject.value, content: content.value, due: due.value })
    ui.toast('长作业已添加 ✓', 'ok')
    content.value = ''
    emit('added')
    emit('close')
  } catch (e) {
    msg.value = e.message
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="mask" @click.self="!saving && emit('close')">
      <div class="box" :inert="saving">
        <div class="head">
          <b>➕ 添加长作业</b>
          <button class="btn ghost sm" @click="emit('close')">✕</button>
        </div>
        <div class="tip">显示在对应学科详情中，截止日次日消失。</div>
        <div class="field">
          <label>学科</label>
          <select ref="subjectEl" v-model="subject" class="select">
            <option v-for="s in subjects" :key="s" :value="s">{{ s }}</option>
          </select>
        </div>
        <div class="field">
          <label>作业内容（纯文本，≤500 字）</label>
          <textarea v-model="content" class="textarea" rows="3" maxlength="500" placeholder="如：完成研究报告，开学后上交"></textarea>
        </div>
        <div class="field">
          <label>截止日期（当天仍显示）</label>
          <input v-model="due" type="date" class="input" :min="todayDate" />
        </div>
        <button class="btn primary" style="width: 100%" :disabled="saving" @click="save">保存长作业</button>
        <div v-if="msg" class="msg">{{ msg }}</div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.mask {
  position: fixed;
  inset: 0;
  z-index: 300; /* 盖住学科详情模态（BaseModal 250） */
  display: grid;
  place-items: center;
  background: rgb(0 0 0 / 50%);
  backdrop-filter: blur(2px);
  padding: 16px;
}

.box {
  width: min(560px, calc(100vw - 32px));
  max-height: 86vh;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 10px;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel-solid);
  box-shadow: var(--shadow-lg);
  padding: 16px 18px 18px;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.tip {
  font-size: 13px;
  line-height: 1.6;
  color: var(--text-dim);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 9px 12px;
}

.msg {
  font-size: 13px;
  color: var(--danger);
  background: color-mix(in srgb, var(--danger) 10%, transparent);
  border: 1px solid var(--danger);
  border-radius: var(--radius-sm);
  padding: 8px 12px;
}
</style>
