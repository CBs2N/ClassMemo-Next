<script setup>
// 操作日志：中文表格（时间 / 操作人 / 操作 / 对象 / 详情）+ 导出 TSV + 原版 Nginx 访问日志终端视图。
// 权限口径与 legacy 一致：
//   电教委员 → 全功能；班主任（超管但非电教委员）→ 「维护中」；其余 → 「权限不足」。
// 服务端对非电教委员的超管返回 503「日志功能维护中」，对等级不足返回 403。
import { ref, computed, watch, inject, onMounted, nextTick } from 'vue'
import { api } from '../../api/client'
import { useAuthStore } from '../../stores/auth'
import { useUiStore } from '../../stores/ui'
import BaseModal from '../../components/BaseModal.vue'
import { actionText } from './action-names'

const auth = useAuthStore()
const ui = useUiStore()
const savedTick = inject('adminSavedTick', ref(0))

const logs = ref([])
const loading = ref(true)
const msg = ref('')

// 下载（raw-logs 导出 TSV）
const downloading = ref(false)

// 原版日志（access.log 终端视图）
const rawView = ref(false)
const rawLines = ref([])
const rawPath = ref('')
const rawLoading = ref(false)
const rawErr = ref('')
const termRef = ref(null)

// 日志路径设置
const pathOpen = ref(false)
const pathInput = ref('')
const pathSaving = ref(false)

// 电教委员才有完整日志；其它超管只看到「维护中」
const canView = computed(() => auth.isElecAdmin)
const mode = computed(() =>
  auth.isElecAdmin ? 'full' : auth.isSuper ? 'maintenance' : 'forbidden',
)

async function load() {
  loading.value = true
  msg.value = ''
  try {
    const r = await api.get('/api/admin/logs?limit=300')
    logs.value = r.logs || []
  } catch (e) {
    msg.value = e.message
  } finally {
    loading.value = false
  }
}
onMounted(() => {
  if (canView.value) load()
})
// 别的 tab 保存后电教委员的日志要跟着刷新
watch(savedTick, () => {
  if (canView.value) load()
})

/** 导出原始日志：前端拼 TSV（带 BOM，Excel 打开不乱码） */
async function download() {
  downloading.value = true
  try {
    const r = await api.get('/api/admin/raw-logs?limit=5000')
    const list = r.logs || []
    const lines = ['created_at\tactor\taction\ttarget\tdetail']
    for (const l of list) {
      lines.push(
        [l.created_at, l.actor, l.action, l.target, l.detail]
          .map((v) => String(v || '').replace(/[\t\n]/g, ' '))
          .join('\t'),
      )
    }
    const blob = new Blob(['\uFEFF' + lines.join('\n')], { type: 'text/plain;charset=utf-8' })
    const a = document.createElement('a')
    const now = new Date()
    const day = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}-${String(now.getDate()).padStart(2, '0')}`
    a.href = URL.createObjectURL(blob)
    a.download = 'memo-logs-' + day + '.txt'
    a.click()
    URL.revokeObjectURL(a.href)
    ui.toast(`已下载 ${list.length} 条日志`)
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    downloading.value = false
  }
}

// ---------- 原版日志（终端视图） ----------
function toggleRaw() {
  rawView.value = !rawView.value
  if (rawView.value) loadRaw()
}
async function loadRaw() {
  rawLoading.value = true
  rawErr.value = ''
  try {
    const r = await api.get('/api/admin/syslog?lines=300')
    rawLines.value = r.lines || []
    rawPath.value = r.path || ''
    await nextTick()
    if (termRef.value) termRef.value.scrollTop = termRef.value.scrollHeight
  } catch (e) {
    rawLines.value = []
    rawErr.value = e.message
  } finally {
    rawLoading.value = false
  }
}
/** 日志行里可能带尖括号等字符，先转义再拼 HTML */
function esc(s) {
  return String(s).replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c])
}
/** 把一行 access.log 拆成 actor / 时间 / 方法 / 状态码 / 路径 / UA */
const LOG_RE =
  /^(\S+) \S+ \S+ \[([^\]]+)\] [＂"]([^＂"]*)[＂"] (\d{3}) (\S+)(?: [＂"]([^＂"]*)[＂"] [＂"]([^＂"]*)[＂"])?/
function renderLine(line) {
  const m = String(line).match(LOG_RE)
  if (!m) return `<span class="dim">${esc(line)}</span>`
  const [, actor, tt, req, status, path, extra, ua] = m
  const code = Number(status)
  const cls = code >= 400 ? 'st-err' : code >= 300 ? 'st-warn' : 'st-ok'
  let html =
    `<span class="actor">${esc(actor)}</span> ` +
    `<span class="tt">[${esc(tt)}]</span> ` +
    `<span class="req">${esc(req)}</span> ` +
    `<b class="${cls}">${esc(status)}</b> ` +
    `<span class="tt">${esc(path)}</span>`
  if (extra && extra !== '-') html += ` <span class="dim">${esc(extra)}</span>`
  if (ua) {
    const short = ua.slice(0, 90)
    html += ` <span class="dim">${esc(short)}${ua.length > 90 ? '…' : ''}</span>`
  }
  return html
}

// ---------- 日志路径设置 ----------
function openPath() {
  pathInput.value = ''
  pathOpen.value = true
}
async function savePath() {
  pathSaving.value = true
  try {
    const r = await api.put('/api/admin/syslog', { path: pathInput.value.trim() })
    ui.toast(r.path ? `日志路径已设置：${r.path}` : '已清除路径，恢复自动探测')
    pathOpen.value = false
    loadRaw()
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    pathSaving.value = false
  }
}
</script>

<template>
  <div>
    <div class="section-row">
      <div class="section-title">日志</div>
      <div v-if="mode === 'full'" class="row">
        <button class="btn ghost sm" @click="toggleRaw">{{ rawView ? '📋 常规视图' : '🖥 原版日志' }}</button>
        <button class="btn ghost sm" :disabled="downloading" @click="download">📥 下载日志</button>
      </div>
    </div>

    <!-- 班主任：服务端对非电教委员的超管返回 503「日志功能维护中」 -->
    <div v-if="mode === 'maintenance'" class="card perm maint">
      🛠 <b>日志功能维护中</b>
      <div class="muted small">日志系统升级中，请稍后再试。</div>
    </div>

    <div v-else-if="mode === 'forbidden'" class="card perm forbid">
      ⛔ <b>权限不足</b>
      <div class="muted small">操作日志仅电教委员可查看。</div>
    </div>

    <template v-else>
      <!-- 原版日志（终端视图） -->
      <div v-if="rawView">
        <div class="row sys-head">
          <b>🌐 系统访问日志（access.log）</b>
          <span class="spacer"></span>
          <button class="btn ghost sm" @click="openPath">⚙ 日志路径</button>
        </div>
        <div class="terminal">
          <div class="term-bar">
            <span class="dot red"></span>
            <span class="dot yellow"></span>
            <span class="dot green"></span>
          </div>
          <div ref="termRef" class="term-body">
            <div class="term-line"><span class="dim">$ tail access.log …</span></div>
            <div v-if="rawLoading" class="term-line" />
            <div v-else-if="rawErr" class="term-line"><span class="st-err">✗ {{ rawErr }}</span></div>
            <template v-else>
              <div class="term-line"><span class="dim">$ tail -n 300 access.log …</span></div>
              <div
                v-for="(line, i) in rawLines"
                :key="i"
                class="term-line"
                v-html="renderLine(line)"
              ></div>
              <div v-if="!rawLines.length" class="term-line">
                <span class="dim">(empty — 日志文件为空)</span>
              </div>
            </template>
            <div class="term-line">
              <span class="dim">— 显示最近 {{ rawLines.length }} 行 · 源文件 {{ rawPath }} —</span>
            </div>
            <div class="term-line"><span class="dim">$ </span><span class="term-cursor"></span></div>
          </div>
        </div>
      </div>

      <!-- 常规视图：操作日志表格 -->
      <div v-else class="card pad-0 table-wrap">
        <table class="table">
          <thead>
            <tr>
              <th>时间</th><th>操作人</th><th>操作</th><th>对象</th><th>详情</th>
            </tr>
          </thead>
          <tbody>
            <tr v-if="loading">
              <td colspan="5" class="muted center">加载中…</td>
            </tr>
            <tr v-else-if="msg">
              <td colspan="5" class="msg center">{{ msg }}</td>
            </tr>
            <tr v-else-if="!logs.length">
              <td colspan="5" class="muted center">暂无日志</td>
            </tr>
            <tr v-for="l in logs" :key="l.id">
              <td class="nowrap">{{ l.created_at }}</td>
              <td class="nowrap">{{ l.actor_name || l.actor }}</td>
              <td class="nowrap">{{ actionText(l.action) }}</td>
              <td class="nowrap">{{ l.target }}</td>
              <td class="wrap-cell">{{ l.detail }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </template>

    <!-- 日志路径设置 -->
    <BaseModal v-model="pathOpen" title="日志路径设置" width="460px">
      <div class="field">
        <label>系统日志绝对路径（留空恢复自动探测）</label>
        <input
          v-model="pathInput"
          class="input"
          placeholder="例如 /www/wwwlogs/xxx-access.log"
          @keydown.enter="savePath"
        />
      </div>
      <template #footer>
        <button class="btn" @click="pathOpen = false">取消</button>
        <button class="btn primary" :disabled="pathSaving" @click="savePath">保存</button>
      </template>
    </BaseModal>
  </div>
</template>

<style scoped>
.section-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  margin-bottom: 12px;
}

.section-title {
  font-size: 15px;
  font-weight: 800;
}

.table-wrap {
  overflow: auto;
}

.table {
  min-width: 640px;
}

.nowrap {
  white-space: nowrap;
}

.wrap-cell {
  word-break: break-word;
}

.center {
  text-align: center;
}

.perm {
  text-align: center;
  padding: 26px 16px;
  font-size: 15px;
}

.perm.maint b {
  color: var(--warn);
}

.perm.forbid b {
  color: var(--danger);
}

.small {
  font-size: 13px;
}

.msg {
  color: var(--danger);
  font-size: 13px;
}

.sys-head {
  margin-bottom: 10px;
  font-size: 14px;
}

.terminal {
  border: 1px solid var(--line);
  border-radius: 12px;
  overflow: hidden;
  box-shadow: var(--shadow);
  font-family: ui-monospace, Consolas, 'Courier New', monospace;
  background: var(--panel-solid);
}

.term-bar {
  display: flex;
  align-items: center;
  gap: 7px;
  padding: 9px 13px;
  background: var(--hover);
  border-bottom: 1px solid var(--line);
}

.term-bar .dot {
  width: 11px;
  height: 11px;
  border-radius: 50%;
}

.term-bar .dot.red {
  background: var(--danger);
}

.term-bar .dot.yellow {
  background: var(--warn);
}

.term-bar .dot.green {
  background: var(--ok);
}

.term-body {
  padding: 14px 16px;
  max-height: 540px;
  overflow: auto;
  color: var(--text);
  font-size: 12.5px;
  line-height: 1.75;
  white-space: pre-wrap;
  word-break: break-all;
  text-align: left;
}

.term-line {
  text-align: left;
}

.term-body .tt {
  color: var(--text-dim);
}

.term-body .actor {
  color: var(--accent);
}

.term-body .dim {
  color: var(--text-dim);
}

.term-body .req {
  color: var(--text);
}

.term-body .st-ok {
  color: var(--ok);
}

.term-body .st-warn {
  color: var(--warn);
}

.term-body .st-err {
  color: var(--danger);
}

.term-cursor {
  display: inline-block;
  width: 8px;
  height: 14px;
  background: var(--ok);
  vertical-align: -2px;
  animation: blink 1s step-end infinite;
}

@keyframes blink {
  50% {
    opacity: 0;
  }
}

.field {
  margin-bottom: 12px;
}
</style>
