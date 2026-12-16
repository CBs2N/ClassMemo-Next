<script setup>
// 悄悄话举报：被举报的消息 + 所在会话上下文（最后 20 条）。
// 可以「标记已处理」（保留记录方便回查）或「删除这条消息」（双方都看不到了）。
// 对应 legacy 的 DmReportsTab。
import { ref, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()

const reports = ref([])
const loading = ref(true)
const msg = ref('')

async function load() {
  loading.value = true
  msg.value = ''
  try {
    const r = await api.get('/api/admin/dm-reports')
    reports.value = r.reports || []
  } catch (e) {
    msg.value = e.message
  } finally {
    loading.value = false
  }
}
onMounted(load)

/** 标记已处理：只标记，不删消息 */
async function markDone(r) {
  try {
    await api.post(`/api/admin/dm-reports/${r.id}/done`)
    ui.toast('已标记')
    load()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}

/** 删除被举报的那条消息：不可恢复，要二次确认 */
async function removeMessage(r) {
  const ok = await ui.confirm('删除这条消息？删掉后双方都看不到了。', true)
  if (!ok) return
  try {
    await api.del(`/api/messages/${r.id}`)
    ui.toast('已删除')
    load()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}
</script>

<template>
  <div>
    <div class="section-title">举报</div>
    <div class="tip">
      平时任何人（含管理员）都看不到悄悄话；仅收件人举报后此处可见，含匿名发件人真实姓名。
    </div>

    <div v-if="loading" class="card muted center">加载中…</div>
    <div v-else-if="msg" class="card msg">{{ msg }}</div>
    <div v-else-if="!reports.length" class="card muted center">没有待处理的举报</div>

    <div v-for="r in reports" :key="r.id" class="card rep" :class="{ handled: r.reportHandled }">
      <div class="rep-title">
        <span v-if="r.anonymous">🌫️ </span>
        {{ r.fromName }} → {{ r.toName }}
        <span v-if="r.reportHandled" class="tag dim">已处理</span>
        <span v-else class="tag err">待处理</span>
      </div>
      <div class="meta">
        举报人：{{ r.reporter }}　·　{{ r.reportedAt || '' }}
        <template v-if="r.reason">　·　理由：{{ r.reason }}</template>
      </div>

      <div class="muted ctx-label">对话上下文（被举报条已标出）：</div>
      <div class="ctx-list">
        <div v-for="c in r.context" :key="c.id" class="ctx-item" :class="{ flagged: !!c.reportId }">
          <div><b>{{ c.by }}</b> · {{ c.at }}</div>
          <div class="ctx-text">{{ c.text }}</div>
        </div>
      </div>

      <div class="row acts">
        <button v-if="!r.reportHandled" class="btn ghost sm" @click="markDone(r)">标记已处理</button>
        <button class="btn danger sm" @click="removeMessage(r)">删除这条消息</button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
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

.card {
  margin-bottom: 12px;
}

.center {
  text-align: center;
}

.rep.handled {
  opacity: 0.6;
}

.rep-title {
  font-size: 15px;
  font-weight: 700;
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.meta {
  margin-top: 4px;
  font-size: 13px;
}

.ctx-label {
  margin-top: 10px;
  font-size: 13px;
}

.ctx-list {
  margin-top: 6px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.ctx-item {
  padding: 7px 11px;
  border-radius: 10px;
  font-size: 13px;
  background: var(--hover);
  border: 1px solid var(--line);
}

.ctx-item.flagged {
  background: rgb(220 38 38 / 8%);
  border-color: var(--danger);
}

.ctx-text {
  margin-top: 3px;
  white-space: pre-wrap;
  word-break: break-word;
}

.acts {
  margin-top: 10px;
}

.msg {
  color: var(--danger);
  font-size: 13px;
}

.tag.dim {
  background: var(--hover);
  color: var(--text-dim);
}
</style>
