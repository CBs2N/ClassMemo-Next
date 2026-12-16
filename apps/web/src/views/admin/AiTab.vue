<script setup>
// AI 助手设置：模式 / AstrBot 接入 / 模型卡片 / 上下文 / 用量统计 / AstrBot 会话清理。
// 对应 legacy 的 AiTab。
//
// 密钥口径：服务端只回 hasAstrbotKey / models[].hasKey 布尔，**不回显明文**。
// 输入框一律 type="password"、初始为空、留空 = 不修改。
import { ref, computed, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

// ---------- 主配置 ----------
const enabled = ref(false)
const mode = ref('astrbot')
const astrbotUrl = ref('')
const astrbotKey = ref('') // 输入框里的新 Key；空 = 不改
const hasAstrbotKey = ref(false)
const systemPrompt = ref('')
const dailyLimit = ref(20)
const context = ref(true)
const ctxDays = ref(7)
const assistantName = ref('')
const defaultName = ref('')
const models = ref([])

const msg = ref('')
const saving = ref(false)
const testing = ref(false)

// ---------- 上下文预览 ----------
const ctxPreview = ref('')
const ctxText = ref('')
const ctxHas = ref(false)

// ---------- 用量统计 ----------
const stats = ref(null)
const statsErr = ref('')
const statsLoading = ref(true)

// ---------- AstrBot 会话 ----------
const sessions = ref(null)
const sessionsErr = ref('')
const sessionsLoading = ref(false)

/** 空白模型卡片的形状 */
function emptyModel() {
  return {
    id: '',
    label: '',
    model: '',
    baseUrl: '',
    apiKey: '',
    provider: '',
    isDefault: false,
    hasKey: false,
    result: '',
    testing: false,
  }
}

async function load() {
  try {
    const r = await api.get('/api/ai-chat')
    const c = (r && r.config) || {}
    enabled.value = !!c.enabled
    mode.value = c.mode || 'astrbot'
    astrbotUrl.value = c.astrbotUrl || ''
    astrbotKey.value = '' // Key 永远不回显
    hasAstrbotKey.value = !!c.hasAstrbotKey
    systemPrompt.value = c.systemPrompt || ''
    dailyLimit.value = c.dailyLimit || 0
    context.value = c.context !== false
    ctxDays.value = Number(c.ctxDays || 7)
    assistantName.value = c.assistantName || ''
    defaultName.value = c.defaultName || ''
    models.value = (Array.isArray(c.models) ? c.models : []).map((m) => ({
      ...emptyModel(),
      ...m,
      apiKey: '', // 同上：只认 hasKey，不回显明文
      result: '',
      testing: false,
    }))
    // 一张默认卡都没有就补一张（服务端也按「第一张是默认」兜底）
    if (models.value.length && !models.value.some((m) => m.isDefault)) {
      models.value[0].isDefault = true
    }
  } catch (e) {
    msg.value = e.message
  }
}

onMounted(() => {
  load()
  loadStats()
})

// ---------- 模型卡片 ----------
function addModel() {
  models.value.push({ ...emptyModel(), isDefault: models.value.length === 0 })
}
function removeModel(i) {
  const wasDefault = models.value[i].isDefault
  models.value.splice(i, 1)
  // 删掉的正好是默认卡 → 默认权交给第一张
  if (wasDefault && models.value.length) models.value[0].isDefault = true
}
function setDefault(i) {
  models.value.forEach((m, k) => {
    m.isDefault = k === i
  })
}
/** 单张卡片 → 请求体（Key 留空就送空串，服务端按 id 保留原值） */
function cardPayload(m) {
  return {
    id: m.id || '',
    label: (m.label || '').trim(),
    model: (m.model || '').trim(),
    baseUrl: (m.baseUrl || '').trim(),
    apiKey: (m.apiKey || '').trim(),
    provider: (m.provider || '').trim(),
    isDefault: !!m.isDefault,
  }
}
/** 全部卡片 → 请求体（显示名与模型 ID 互相顶替，全空的丢弃） */
function modelPayloads() {
  const list = []
  for (const m of models.value) {
    const p = cardPayload(m)
    if (!p.label && !p.model) continue
    if (!p.label) p.label = p.model
    if (!p.model) p.model = p.label
    list.push(p)
  }
  return list
}

// ---------- 保存 ----------
async function save() {
  msg.value = ''
  saving.value = true
  try {
    const body = {
      enabled: enabled.value,
      mode: mode.value,
      astrbotUrl: astrbotUrl.value.trim(),
      systemPrompt: systemPrompt.value,
      dailyLimit: Number(dailyLimit.value) || 0,
      context: context.value,
      ctxDays: Number(ctxDays.value),
      assistantName: assistantName.value,
      models: modelPayloads(),
    }
    // Key 留空就不带这个字段：服务端「未传即保留」，不会把已存的 Key 抹掉
    const key = astrbotKey.value.trim()
    if (key) body.astrbotKey = key
    await api.put('/api/ai-chat', body)
    msg.value = '✓ 已保存，即时生效'
    ui.toast('AI 配置已保存')
    await load()
    bumpSaved()
  } catch (e) {
    msg.value = e.message
  } finally {
    saving.value = false
  }
}

/** 单卡就地测试（不需要先保存） */
async function testCard(m) {
  m.result = '测试中（最长等 2 分钟）…'
  m.testing = true
  try {
    const r = await api.post('/api/ai/test', { card: cardPayload(m) })
    m.result = '✓ 通了：' + String(r.reply || '').slice(0, 200)
  } catch (e) {
    m.result = '✗ ' + e.message
  } finally {
    m.testing = false
  }
}

/** 测已保存的默认卡 */
async function testDefault() {
  msg.value = '测试中（最长等 2 分钟）…'
  testing.value = true
  try {
    const selected = models.value.find((m) => m.isDefault) || models.value[0]
    const r = await api.post('/api/ai/test', { modelId: selected ? selected.id || '' : '' })
    msg.value = `✓ 连通成功，AI 回复：${String(r.reply || '').slice(0, 200)}`
  } catch (e) {
    msg.value = '✗ ' + e.message
  } finally {
    testing.value = false
  }
}

// ---------- 上下文预览 ----------
async function previewContext() {
  ctxPreview.value = '加载中…'
  ctxHas.value = false
  try {
    const r = await api.get('/api/ai/context-preview')
    const errors = r.errors && r.errors.length ? r.errors.join('; ') : ''
    if (!r.contextEnabled) {
      ctxPreview.value = '⚠ 未开启「让 AI 了解班级信息」，AI 收不到班级数据。'
    } else if (r.context) {
      ctxPreview.value =
        `✓ 数据正常，共 ${r.length} 字` + (errors ? `（部分数据出错：${errors}）` : '')
    } else {
      ctxPreview.value =
        '✗ 数据为空，AI 收不到任何班级信息' + (errors ? `。错误：${errors}` : '')
    }
    ctxText.value = r.context || ''
    ctxHas.value = !!r.context
  } catch (e) {
    ctxPreview.value = e.message
    ctxText.value = ''
    ctxHas.value = false
  }
}

// ---------- 用量统计 ----------
/** 大数字省略成「万」 */
function fmtNum(n) {
  const v = Number(n) || 0
  if (v >= 10000) return (v / 10000).toFixed(2) + ' 万'
  return v.toLocaleString('zh-CN')
}
const hasToken = computed(() => {
  const s = stats.value
  return !!(s && (s.tokCalls > 0 || s.inTok > 0 || s.outTok > 0))
})
const tokenNote = computed(() => {
  const s = stats.value
  if (!s) return ''
  if (!s.tokCalls) return '（历史数据，未记录逐次覆盖情况）'
  return `（其中 ${s.tokCalls}/${s.calls} 次拿到精确值${s.tokCalls < s.calls ? '，其余次上游没回传' : ''}）`
})

async function loadStats() {
  statsLoading.value = true
  statsErr.value = ''
  try {
    const r = await api.get('/api/admin/ai-stats')
    stats.value = (r && r.stats) || null
  } catch (e) {
    statsErr.value = e.message
  } finally {
    statsLoading.value = false
  }
}

// ---------- AstrBot 会话清理 ----------
async function loadSessions() {
  sessionsLoading.value = true
  sessions.value = null
  sessionsErr.value = ''
  try {
    sessions.value = await api.get('/api/admin/astrbot-sessions')
  } catch (e) {
    sessionsErr.value = e.message
  } finally {
    sessionsLoading.value = false
  }
}
async function cleanSessions() {
  const stale = (sessions.value && sessions.value.stale) || []
  if (!stale.length) return
  const ok = await ui.confirm(
    `删除这 ${stale.length} 个废弃会话？仅限本站创建且无人使用，删除不可恢复。`,
    true,
  )
  if (!ok) return
  sessionsErr.value = '清理中…'
  try {
    const r = await api.post('/api/admin/astrbot-sessions/clean', { ids: stale })
    ui.toast(`已清理 ${r.deleted} 个废弃会话`)
    await loadSessions()
    bumpSaved()
  } catch (e) {
    sessionsErr.value = '清理失败：' + e.message
  }
}
</script>

<template>
  <div>
    <div class="section-title">AI</div>

    <div class="card">
      <div class="tip">
        <b>AstrBot</b> 需 v4.18.0+，WebUI 建 API Key 并勾选 <code>chat</code>；
        <b>OpenAI 兼容</b> 支持智谱、DeepSeek、通义等。密钥不回显，留空即保留。
      </div>

      <label class="switch">
        <input v-model="enabled" type="checkbox" />
        <span>启用 AI 助手（按账号限次）</span>
      </label>

      <div class="field">
        <label>模式</label>
        <select v-model="mode" class="select">
          <option value="astrbot">AstrBot（已有机器人）</option>
          <option value="openai">OpenAI 兼容</option>
        </select>
      </div>

      <template v-if="mode === 'astrbot'">
        <div class="field">
          <label>AstrBot 地址</label>
          <input v-model="astrbotUrl" class="input" placeholder="http://127.0.0.1:6185" />
        </div>
        <div class="field">
          <label>AstrBot API Key</label>
          <input
            v-model="astrbotKey"
            class="input"
            type="password"
            autocomplete="new-password"
            :placeholder="hasAstrbotKey ? '已保存（留空不改）' : 'abk_...（留空保留）'"
          />
        </div>
      </template>

      <!-- 模型卡片：一卡 = 一个服务商 -->
      <div class="field">
        <div class="row models-head">
          <label>模型（一卡一服务商）</label>
          <button type="button" class="btn ghost sm" @click="addModel">＋ 添加</button>
        </div>
        <div class="model-cards">
          <div v-if="!models.length" class="cards-empty">还没有模型，添加后同学才能使用 AI。</div>
          <div
            v-for="(m, i) in models"
            :key="m.id || 'new' + i"
            class="model-card"
            :class="{ def: m.isDefault }"
          >
            <div class="mc-head">
              <label class="mc-def">
                <input
                  type="radio"
                  name="mcDefault"
                  :checked="m.isDefault"
                  @change="setDefault(i)"
                />
                <span>默认</span>
              </label>
              <span class="row">
                <button type="button" class="btn sm" :disabled="m.testing" @click="testCard(m)">测试</button>
                <button type="button" class="btn danger sm" @click="removeModel(i)">删除</button>
              </span>
            </div>
            <div class="mc-grid">
              <div class="field">
                <label>显示名</label>
                <input v-model="m.label" class="input" maxlength="20" placeholder="DeepSeek" />
              </div>
              <div class="field">
                <label>模型 ID</label>
                <input v-model="m.model" class="input" maxlength="100" placeholder="deepseek-chat" />
              </div>
              <div class="field">
                <label>供应商（AstrBot 用）</label>
                <input v-model="m.provider" class="input" maxlength="60" placeholder="可留空" />
              </div>
              <div class="field wide">
                <label>接口地址</label>
                <input v-model="m.baseUrl" class="input" maxlength="300" placeholder="https://api.deepseek.com/v1" />
              </div>
              <div class="field wide">
                <label>API Key</label>
                <input
                  v-model="m.apiKey"
                  class="input"
                  maxlength="200"
                  type="password"
                  autocomplete="new-password"
                  :placeholder="m.hasKey ? '已保存（留空不改）' : 'sk-...（填写此卡片的 Key）'"
                />
              </div>
            </div>
            <div
              v-if="m.result"
              class="mc-result"
              :class="{ ok: m.result.startsWith('✓'), bad: m.result.startsWith('✗') }"
            >
              {{ m.result }}
            </div>
          </div>
        </div>
        <div class="muted small">
          地址、Key、模型 ID 均在卡片；圆圈为默认；仅卡片内模型可用；Key 留空沿用；测试无需保存。
        </div>
      </div>

      <div class="divider"></div>
      <div class="set-title">⚙️ 设置</div>

      <div class="field">
        <label>
          助手名称
          <span class="small-label">留空显示「{{ defaultName }}」</span>
        </label>
        <input v-model="assistantName" class="input" maxlength="20" placeholder="如：班级小助手" />
      </div>
      <div class="field">
        <label>系统提示词（OpenAI 兼容生效）</label>
        <textarea
          v-model="systemPrompt"
          class="textarea"
          rows="3"
          maxlength="2000"
          placeholder="你是高中学习助手，用中文简洁回答，鼓励独立思考，不直接给作业答案。"
        ></textarea>
      </div>
      <div class="field">
        <label>每人每天次数上限（0 = 不限）</label>
        <input v-model="dailyLimit" class="input" type="number" min="0" max="999" placeholder="20" />
      </div>
      <div class="field">
        <label class="switch">
          <input v-model="context" type="checkbox" />
          <span>让 AI 了解班级信息</span>
        </label>
        <div class="muted small">可回答作业、通知、值日等问题；公告与倒计时始终全量提供。</div>
      </div>
      <div class="field">
        <label>作业回溯范围</label>
        <select v-model="ctxDays" class="select">
          <option :value="7">最近 7 天（默认，最省）</option>
          <option :value="30">最近 1 个月</option>
          <option :value="90">最近 3 个月</option>
          <option :value="180">最近半年</option>
          <option :value="365">最近一年</option>
        </select>
        <div class="muted small">范围越大，费用与耗时越高；7 天给全文，更早只列有作业的日期。</div>
      </div>

      <div class="row">
        <button class="btn primary grow" :disabled="saving" @click="save">保存配置</button>
        <button class="btn ghost grow" :disabled="testing" @click="testDefault">🔗 测试连通</button>
      </div>
      <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
    </div>

    <!-- AI 实际看到的班级数据 -->
    <div class="card">
      <div class="row head">
        <b>🔍 AI 看到的内容</b>
        <span class="spacer"></span>
        <button class="btn ghost sm" @click="previewContext">预览</button>
      </div>
      <div class="tip">显示每次提问实际发给 AI 的班级数据；AI 答不出时先看这里。</div>
      <div v-if="ctxPreview" class="msg" :class="{ ok: ctxPreview.startsWith('✓') }">{{ ctxPreview }}</div>
      <pre v-if="ctxHas" class="ctx-box">{{ ctxText }}</pre>
    </div>

    <!-- 用量统计 -->
    <div class="card">
      <div class="row head">
        <b>📊 用量统计</b>
        <span class="spacer"></span>
        <button class="btn ghost sm" @click="loadStats">刷新</button>
      </div>
      <div class="tip">
        统计次数与字数；OpenAI 兼容可拿精确 token，AstrBot 只记字数。输入字数含班级数据。
      </div>
      <div v-if="statsLoading" class="muted">加载中…</div>
      <div v-else-if="statsErr" class="msg">{{ statsErr }}</div>
      <div v-else-if="!stats || !stats.calls" class="muted small">暂无使用记录</div>
      <template v-else>
        <div class="stat-line">
          <div>总提问 <b class="hl">{{ stats.calls }}</b> 次</div>
          <div>输入 <b>{{ fmtNum(stats.inChars) }}</b> 字</div>
          <div>输出 <b>{{ fmtNum(stats.outChars) }}</b> 字</div>
          <div>累计 <b class="hl">{{ fmtNum(stats.total) }}</b> 字</div>
        </div>
        <div v-if="hasToken" class="tok-line">
          <div class="tok-title">精确 token{{ tokenNote }}</div>
          <div>输入 <b>{{ fmtNum(stats.inTok) }}</b></div>
          <div>输出 <b>{{ fmtNum(stats.outTok) }}</b></div>
          <div>合计 <b class="hl">{{ fmtNum((stats.inTok || 0) + (stats.outTok || 0)) }}</b></div>
        </div>
        <div v-else class="tip">
          {{ stats.tokNote || '当前 AI 服务没有返回 token 用量，只能统计字数。' }}
        </div>
        <div class="table-wrap">
          <table class="table">
            <thead>
              <tr>
                <th>使用人</th>
                <th class="right">提问次数</th>
                <th class="right">输入字数</th>
                <th class="right">输出字数</th>
                <th class="right">合计字数</th>
                <th>最近使用</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="u in stats.byUser" :key="u.id">
                <td class="nowrap">{{ u.name }}</td>
                <td class="right nowrap">{{ u.calls }}</td>
                <td class="right nowrap">{{ fmtNum(u.inChars) }}</td>
                <td class="right nowrap">{{ fmtNum(u.outChars) }}</td>
                <td class="right nowrap"><b>{{ fmtNum(u.total) }}</b></td>
                <td class="muted small">{{ u.lastAt || '' }}</td>
              </tr>
            </tbody>
          </table>
        </div>
        <div class="muted small">更新于 {{ stats.updatedAt || '—' }} · 输入字数含班级实时数据</div>
      </template>
    </div>

    <!-- AstrBot 会话清理 -->
    <div class="card">
      <div class="row head">
        <b>🧹 AstrBot 会话清理</b>
        <span class="spacer"></span>
        <button class="btn ghost sm" :disabled="sessionsLoading" @click="loadSessions">
          {{ sessionsLoading ? '检查中…' : '检查' }}
        </button>
      </div>
      <div class="tip">
        AstrBot 会话不自动过期；新版每人固定一个，不再新增。仅清理本站 <code>memoapp-</code> 前缀且当前无人使用的会话。
      </div>
      <div v-if="sessionsErr" class="msg">{{ sessionsErr }}</div>
      <template v-if="sessions">
        <template v-if="sessions.ours">
          <div class="stat-line">
            <div>AstrBot 总会话 <b>{{ sessions.total }}</b></div>
            <div>本站创建 <b>{{ sessions.ours }}</b></div>
            <div>在用 <b class="ok">{{ sessions.activeCount }}</b></div>
            <div>可清理 <b class="bad">{{ sessions.stale.length }}</b></div>
          </div>
          <button v-if="sessions.stale.length" class="btn danger" @click="cleanSessions">
            🧹 清理这 {{ sessions.stale.length }} 个废弃会话
          </button>
          <div v-else class="tip">没有废弃会话。</div>
          <div class="table-wrap sess-table">
            <table class="table">
              <thead>
                <tr><th>会话 ID</th><th>状态</th><th>最后更新</th></tr>
              </thead>
              <tbody>
                <tr v-for="s in sessions.list.slice(0, 200)" :key="s.id">
                  <td class="mono">{{ s.id }}</td>
                  <td>
                    <span v-if="s.active" class="tag ok">在用</span>
                    <span v-else class="tag err">可清理</span>
                  </td>
                  <td class="muted small">{{ s.updatedAt || '—' }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <div v-if="sessions.list.length > 200" class="muted small">
            只列前 200 个，清理会处理全部 {{ sessions.stale.length }} 个。
          </div>
        </template>
        <div v-else class="tip">共 <b>{{ sessions.total }}</b> 个会话，本站 0 个，无需清理。</div>
      </template>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
}

.card {
  margin-bottom: 16px;
}

.head {
  margin-bottom: 10px;
  font-size: 15px;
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
  font-weight: 400;
}

.field {
  margin-bottom: 12px;
}

.models-head {
  justify-content: space-between;
  margin-bottom: 6px;
}

.model-cards {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.cards-empty {
  padding: 14px;
  text-align: center;
  font-size: 13px;
  border: 1px dashed var(--line);
  border-radius: 12px;
}

.model-card {
  border: 1px solid var(--line);
  border-radius: 12px;
  padding: 12px 14px;
  background: var(--panel);
}

.model-card.def {
  border-color: var(--accent);
  box-shadow: 0 0 0 1px var(--accent) inset;
}

.mc-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
}

.mc-def {
  display: flex;
  align-items: center;
  gap: 5px;
  cursor: pointer;
  font-size: 12.5px;
  font-weight: 700;
  color: var(--text-dim);
  user-select: none;
}

.model-card.def .mc-def {
  color: var(--accent-strong);
}

.mc-def input {
  width: auto;
  margin: 0;
  cursor: pointer;
}

.mc-grid {
  display: grid;
  grid-template-columns: 1fr 1.4fr 1fr;
  gap: 8px;
}

.mc-grid .wide {
  grid-column: 1 / -1;
}

.mc-grid label {
  font-size: 11.5px;
  color: var(--text-dim);
}

@media (width <= 640px) {
  .mc-grid {
    grid-template-columns: 1fr;
  }
}

.mc-result {
  margin-top: 8px;
  padding: 7px 10px;
  border-radius: 8px;
  font-size: 12.5px;
  background: var(--hover);
  border: 1px solid var(--line);
  word-break: break-word;
}

.mc-result.ok {
  color: var(--ok);
}

.mc-result.bad {
  color: var(--danger);
}

.set-title {
  font-weight: 800;
  font-size: 14px;
  margin: 6px 0 12px;
  color: var(--accent-strong);
}

.small-label {
  font-weight: 400;
  font-size: 12px;
}

.small {
  font-size: 12px;
  line-height: 1.7;
}

.grow {
  flex: 1;
}

.msg {
  margin-top: 10px;
  font-size: 13px;
  color: var(--danger);
  word-break: break-word;
}

.msg.ok {
  color: var(--ok);
}

.ctx-box {
  white-space: pre-wrap;
  word-break: break-word;
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: 10px;
  padding: 14px;
  font-size: 12.5px;
  line-height: 1.6;
  max-height: 420px;
  overflow: auto;
  margin: 10px 0 0;
}

.stat-line {
  display: flex;
  gap: 18px;
  flex-wrap: wrap;
  margin-bottom: 12px;
  font-size: 14px;
}

.stat-line .hl {
  color: var(--accent-strong);
}

.stat-line .ok {
  color: var(--ok);
}

.stat-line .bad {
  color: var(--danger);
}

.tok-line {
  display: flex;
  gap: 18px;
  flex-wrap: wrap;
  margin-bottom: 12px;
  font-size: 14px;
  padding: 10px 14px;
  background: var(--active-bg);
  border-radius: 10px;
}

.tok-title {
  font-weight: 700;
}

.table-wrap {
  overflow: auto;
}

.sess-table {
  max-height: 320px;
  margin-top: 12px;
}

.right {
  text-align: right;
}

.nowrap {
  white-space: nowrap;
}

.mono {
  font-family: ui-monospace, Consolas, monospace;
  font-size: 12px;
}
</style>
