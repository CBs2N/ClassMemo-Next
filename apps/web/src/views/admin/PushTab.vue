<script setup>
// 每日推送：把当天作业摘要推到群机器人（企业微信 / 钉钉 / 飞书）。
// 另含「自动备份」面板（备份列表 + 立即备份）。
// 对应 legacy 的 PushTab。
import { ref, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

const push = ref({ enabled: false, url: '', time: '08:00', format: 'text', method: 'POST' })
const loaded = ref(false)
const msg = ref('')
const saving = ref(false)
const testing = ref(false)

// 备份面板
const backups = ref(null)
const backupMsg = ref('')
const backupRunning = ref(false)

async function loadBackups() {
  backupMsg.value = ''
  try {
    backups.value = await api.get('/api/backups')
  } catch {
    backups.value = null
    backupMsg.value = '备份列表加载失败'
  }
}

async function load() {
  try {
    const r = await api.get('/api/push')
    const h = (r && r.push) || {}
    push.value = {
      enabled: !!h.enabled,
      url: h.url || '',
      time: h.time || '08:00',
      format: h.format || 'text',
      method: h.method || 'POST',
    }
    loaded.value = true
  } catch (e) {
    loaded.value = false
    msg.value = '推送设置读取失败：' + e.message
  }
  await loadBackups()
}
onMounted(load)

async function save() {
  if (!loaded.value) {
    msg.value = '推送设置尚未读取成功，请重新进入后再保存'
    return
  }
  msg.value = ''
  saving.value = true
  try {
    await api.put('/api/push', {
      push: { ...push.value, url: push.value.url.trim(), time: push.value.time || '08:00' },
    })
    msg.value = '✓ 已保存'
    ui.toast('推送设置已保存')
    bumpSaved()
  } catch (e) {
    msg.value = e.message
  } finally {
    saving.value = false
  }
}

/** 试发：服务端会真的往群里发一条 */
async function test() {
  msg.value = '发送中…'
  testing.value = true
  try {
    const r = await api.post('/api/push/test')
    msg.value = r.ok ? '✓ 测试消息已发送，请查看群' : `发送失败：${r.error || 'HTTP ' + r.status}`
  } catch (e) {
    msg.value = e.message
  } finally {
    testing.value = false
  }
}

/** 手动备份一次 */
async function runBackup() {
  backupRunning.value = true
  try {
    const r = await api.post('/api/backups/run')
    ui.toast(r.ok ? '备份完成 ✓' : '备份失败')
    await loadBackups()
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    backupRunning.value = false
  }
}
</script>

<template>
  <div>
    <div class="section-title">推送</div>

    <div class="card">
      <div class="tip">
        每天把当天作业摘要推到群机器人（企业微信/钉钉/飞书），需填 Webhook。<br />
        <b>企业微信</b> <code>qyapi.weixin.qq.com/cgi-bin/webhook/send?key=xxx</code>；
        <b>钉钉</b> <code>oapi.dingtalk.com/robot/send?access_token=xxx</code>；<b>飞书</b>选 feishu。
      </div>
      <div class="tip warn">
        💡 仅支持企业微信、钉钉、飞书群机器人；个人微信群未开放，建议用企业微信群或手动转发。
      </div>

      <label class="switch">
        <input v-model="push.enabled" type="checkbox" />
        <span>启用每日推送</span>
      </label>
      <div class="field">
        <label>Webhook 地址</label>
        <input v-model="push.url" class="input" placeholder="https://..." />
      </div>
      <div class="field">
        <label>推送时间（每天）</label>
        <input v-model="push.time" type="time" class="input" />
      </div>
      <div class="field">
        <label>消息格式</label>
        <select v-model="push.format" class="select">
          <option value="text">text（企业微信 / 钉钉通用）</option>
          <option value="markdown">markdown（企业微信 / 钉钉更美观）</option>
          <option value="feishu">feishu（飞书机器人专用）</option>
        </select>
      </div>
      <div class="field">
        <label>请求方式</label>
        <select v-model="push.method" class="select">
          <option value="POST">POST（推荐）</option>
          <option value="GET">GET</option>
        </select>
      </div>
      <div class="row">
        <button class="btn primary grow" :disabled="saving || !loaded" @click="save">保存设置</button>
        <button class="btn ghost" :disabled="testing" @click="test">发送测试</button>
      </div>
      <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
    </div>

    <div class="section-title big">自动备份</div>
    <div class="card">
      <div class="tip">每天 0 点备份，保留 3 份，存放于 <code>backups/</code>。</div>
      <div v-if="backupMsg" class="msg">{{ backupMsg }}</div>
      <div v-else-if="backups" class="backup-list muted">
        <template v-if="backups.backups.length">
          备份目录：<code>{{ backups.dir }}</code>
          <div v-for="b in backups.backups" :key="b.file">
            · {{ b.file }}（{{ (b.size / 1024).toFixed(1) }} KB，{{ b.time }}）
          </div>
        </template>
        <template v-else>暂无备份</template>
      </div>
      <div v-else class="muted">加载中…</div>
      <button class="btn ghost" :disabled="backupRunning" @click="runBackup">
        {{ backupRunning ? '备份中…' : '立即备份' }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
}

.section-title.big {
  margin: 26px 0 12px;
}

.card {
  margin-bottom: 16px;
}

.tip {
  font-size: 12.5px;
  color: var(--text-dim);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  margin-bottom: 12px;
  line-height: 1.7;
}

.tip.warn {
  background: rgb(180 83 9 / 8%);
  border-color: var(--warn);
  color: var(--warn);
}

.tip code {
  background: var(--active-bg);
  padding: 1px 6px;
  border-radius: 6px;
}

.switch {
  display: flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
  margin-bottom: 12px;
}

.field {
  margin-bottom: 12px;
}

.grow {
  flex: 1;
}

.backup-list {
  font-size: 13px;
  margin-bottom: 12px;
  line-height: 1.8;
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
