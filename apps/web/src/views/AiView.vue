<script>
// 独立于组件状态，便于针对分块、CRLF、多行 data 与 UTF-8 做验证。
export function createSseParser(onData) {
  const decoder = new TextDecoder('utf-8', { fatal: true })
  const encoder = new TextEncoder()
  let line = []
  let dataLines = []
  let dataBytes = 0
  let skipLf = false
  let atStart = true
  let stopped = false

  function decode(bytes, stream = true) {
    try {
      return decoder.decode(bytes, { stream })
    } catch (_) {
      throw new Error('AI 服务返回了无效 UTF-8 数据，回答可能不完整。')
    }
  }

  function dispatch() {
    if (!dataLines.length) return
    const data = dataLines.join('\n')
    dataLines = []
    dataBytes = 0
    if (onData(data) === false) stopped = true
  }

  function endLine() {
    const text = decode(Uint8Array.from(line))
    line = []
    const value = atStart ? text.replace(/^\uFEFF/, '') : text
    atStart = false
    if (!value) {
      dispatch()
    } else if (!value.startsWith(':')) {
      const colon = value.indexOf(':')
      const field = colon < 0 ? value : value.slice(0, colon)
      const data = colon < 0 ? '' : value.slice(colon + 1).replace(/^ /, '')
      if (field === 'data') {
        dataBytes += encoder.encode(data).length
        if (dataBytes > 2 * 1024 * 1024) throw new Error('AI 服务返回的数据过大')
        dataLines.push(data)
      }
    }
  }

  return {
    push(bytes) {
      if (stopped) return
      for (const byte of bytes) {
        if (skipLf) {
          skipLf = false
          if (byte === 10) continue
        }
        if (byte === 13 || byte === 10) {
          endLine()
          if (stopped) return
          skipLf = byte === 13
        } else {
          line.push(byte)
          if (line.length + dataBytes > 2 * 1024 * 1024) throw new Error('AI 服务返回的数据过大')
        }
      }
    },
    finish() {
      // 最后一个物理行可以收完，但没有空行的事件仍然不完整、不派发。
      if (line.length) endLine()
      decode(new Uint8Array(), false) // 严格检查结尾不完整的 UTF-8 序列
    },
  }
}
</script>

<script setup>
// AI 助手页（移植自旧版 ai.html + js/ai.js）：SSE 流式聊天。
// 聊天记录持久保存在本机浏览器（按账号隔离），刷新/关页面后回来还在；
// 需要重开时用「清空聊天记录」。
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watchEffect } from 'vue'
import { api, withBase } from '../api/client'
import { useAuthStore } from '../stores/auth'
import { useUiStore } from '../stores/ui'
import { renderMarkdown } from './ai/md'
import { clearAiHistory, loadAiHistory, saveAiHistory } from './ai/history'

function openEntertainment(event) {
  if (typeof window.__TAURI_INTERNALS__?.invoke === 'function') {
    event.preventDefault()
    window.location.assign(withBase('/dino'))
  }
}

const auth = useAuthStore()
const ui = useUiStore()

const MAX_KEEP = 200 // 本机最多保留多少条记录（超出丢弃最早的）
const CTX_SEND = 10 // 每次请求带给模型的上下文条数

// —— /api/ai/status 拿到的状态 ——
const enabled = ref(false)
const statusChecked = ref(false)
const assistantName = ref('AI 助手')
const models = ref([])

// —— 聊天数据 ——
// history：真正要持久化的记录 [{role, content, at}]；messages：界面上的气泡列表
// （多了一个流式占位项，流式结束后才把正文写回 history）
const history = ref([])
const messages = ref([])
const busy = ref(false)
const input = ref('')
const msgsEl = ref(null)
const modelWrapEl = ref(null)
let activeController = null
let renderRaf = 0
let disposed = false

// AI 聊天记录存 IndexedDB，键名 ai-history:<用户名>（见 ai/history.js）。
// 聊天正文是敏感内容：localStorage 明文可见、还只有 5MB 配额，都不合适。
const hUser = () => (auth.user ? auth.user.username : 'anon')
const mKey = () => 'ai-model-' + (auth.user ? auth.user.username : 'anon')

const canChat = computed(() => !!auth.user && enabled.value)

// —— 模型切换 ——
const selectedId = ref('')
const menuOpen = ref(false)
// 存的模型可能已经被电教委员从配置里删掉了，那就退回默认模型
// （不是第一个 —— 后台勾的默认是哪一个，同学没选过时就该用哪一个）
const activeModelId = computed(() => {
  const list = models.value
  if (selectedId.value && list.some((m) => m.id === selectedId.value)) return selectedId.value
  const def = list.find((m) => m.isDefault)
  return def ? def.id : list[0] ? list[0].id : ''
})
const activeModel = computed(() => models.value.find((m) => m.id === activeModelId.value) || null)

function pickModel(m) {
  selectedId.value = m.id
  try {
    localStorage.setItem(mKey(), m.id)
  } catch (_) {}
  menuOpen.value = false
  ui.toast('已切换到 ' + m.label)
}

function onModelBtn() {
  if (models.value.length < 2) {
    ui.toast('目前只有这一个模型可选')
    return
  }
  menuOpen.value = !menuOpen.value
}

// 点空白处 / 按 Esc 收起菜单
function onDocClick(e) {
  if (menuOpen.value && modelWrapEl.value && !modelWrapEl.value.contains(e.target)) menuOpen.value = false
}
function onDocKey(e) {
  if (e.key === 'Escape') menuOpen.value = false
}

// —— 顶部状态行：好几个模型时把当前用的是哪个也写出来 ——
const statusText = computed(() => {
  if (!auth.user) return '请先登录'
  if (!statusChecked.value) return '检查可用状态…'
  if (!enabled.value) return '管理员未启用'
  const cur = activeModel.value
  return cur && models.value.length > 1 ? '已启用 · 当前 ' + cur.label : '已启用 · ' + assistantName.value
})

// 助手名三处同步：页面标题 / 标题 / 页脚（标题与页脚在模板里绑定同一个 assistantName）
watchEffect(() => {
  document.title = assistantName.value + ' · 班级门户'
})

// —— 本机聊天记录 ——
async function loadHistory() {
  let arr = []
  try {
    // 一次性迁移：老的 localStorage 记录搬进 IndexedDB，搬完删掉老键（别让用户丢历史）
    arr = await loadAiHistory(hUser())
  } catch (_) {
    arr = []
  }
  history.value = arr
    .filter(
      (m) =>
        m &&
        (m.role === 'user' || m.role === 'assistant') &&
        typeof m.content === 'string' &&
        m.content,
    )
    .slice(-MAX_KEEP)
  // 历史不会在流式过程中变化：载入时渲染一次并缓存，避免 v-for 重复解析。
  messages.value = history.value.map((m) => {
    const message = { ...m }
    if (message.role === 'assistant' && !message.streaming && !message.error) {
      message.html = renderMarkdown(message.content)
    }
    return message
  })
}
async function saveHistory() {
  if (history.value.length > MAX_KEEP) history.value = history.value.slice(-MAX_KEEP)
  try {
    const saved = await saveAiHistory(hUser(), history.value)
    if (!saved) ui.toast('聊天记录保存失败；本次会话仍可继续，但刷新后可能丢失。', 'err')
    return saved
  } catch (_) {
    ui.toast('聊天记录保存失败；本次会话仍可继续，但刷新后可能丢失。', 'err')
    return false
  }
}
async function clearHistory() {
  if (busy.value) return
  if (!history.value.length) {
    ui.toast('暂无聊天记录')
    return
  }
  if (!(await ui.confirm('确定清空本机保存的全部聊天记录吗？此操作不可恢复。', true))) return
  try {
    if (!(await clearAiHistory(hUser()))) {
      ui.toast('聊天记录清空失败，请稍后重试。', 'err')
      return
    }
  } catch (_) {
    ui.toast('聊天记录清空失败，请稍后重试。', 'err')
    return
  }
  history.value = []
  messages.value = []
  ui.toast('聊天记录已清空')
}

function scrollBottom() {
  if (msgsEl.value) msgsEl.value.scrollTop = msgsEl.value.scrollHeight
}
function scrollAfterRender() {
  nextTick(scrollBottom)
}

/* 浏览器自己抛的网络错误也是英文的（Chrome 是 "Failed to fetch"），
 * 而同学这时候最需要看到的其实是"检查一下网络"四个字。 */
function friendlyNetError(e) {
  const m = String((e && e.message) || e || '')
  if (/failed to fetch|networkerror|load failed|network request failed|err_/i.test(m))
    return '🌐 网络连接失败\n可能是断网、Wi-Fi 断了，或者服务器暂时不可用。检查一下网络再发一次。'
  if (/abort/i.test(m)) return '⏹️ 请求已取消'
  return m
}

async function send() {
  const text = input.value.trim()
  if (!text || busy.value || !canChat.value) return
  // 先取上下文，再把当前提问写入历史，避免同一句话在 OpenAI 历史里出现两次。
  const ctx = history.value.slice(-CTX_SEND)
  const controller = new AbortController()
  activeController = controller
  busy.value = true
  input.value = ''

  messages.value.push({ role: 'user', content: text })
  history.value.push({ role: 'user', content: text, at: Date.now() })
  await saveHistory()

  // 流式阶段只显示纯文本；结束后才渲染一次 Markdown，避免表格/代码块闪烁。
  const msg = { role: 'assistant', text: '', content: '', streaming: true, error: false }
  messages.value.push(msg)
  scrollAfterRender()

  let full = ''
  let reader = null
  let doneReceived = false
  let completed = false
  const scheduleRender = () => {
    if (renderRaf) return
    renderRaf = requestAnimationFrame(() => {
      renderRaf = 0
      msg.text = full
      scrollAfterRender()
    })
  }
  const markIncomplete = (reason) => {
    msg.streaming = false
    msg.error = true
    const detail = String(reason || '连接异常').replace(/\n/g, ' ')
    msg.content = full ? full + '\n\n—— 回答未完成：' + detail : '回答失败：' + detail
  }

  try {
    const res = await fetch(withBase('/api/ai/chat'), {
      method: 'POST',
      credentials: 'same-origin',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ message: text, messages: ctx, modelId: activeModelId.value }),
      signal: controller.signal,
    })
    if (!res.ok) {
      const e = await res.json().catch(() => ({}))
      throw new Error(e.error || `请求失败 (${res.status})`)
    }
    if (!res.body) throw new Error('浏览器无法读取流式响应')
    reader = res.body.getReader()
    const parser = createSseParser((raw) => {
      const data = raw.trim()
      if (!data || doneReceived) return
      if (data === '[DONE]') {
        doneReceived = true
        return false
      }
      let event
      try {
        event = JSON.parse(data)
      } catch (_) {
        throw new Error('服务返回了无效数据，请稍后再试。')
      }
      if (event && event.error) {
        throw new Error(
          typeof event.error === 'string' ? event.error : 'AI 服务返回错误，请稍后再试。',
        )
      }
      if (!event || typeof event.delta !== 'string') return
      if (event.mode === 'replace') full = event.delta
      else full += event.delta
      scheduleRender()
    })

    while (!doneReceived) {
      const { done, value } = await reader.read()
      if (done) break
      parser.push(value)
    }
    if (!doneReceived) {
      parser.finish()
      throw new Error('连接异常中断，未收到结束标记。')
    }
    // 已收到 [DONE]，主动释放上游，不继续等待传输层 EOF。
    await reader.cancel().catch(() => {})
    completed = true
  } catch (e) {
    if (disposed) {
      msg.streaming = false
      return
    }
    if (controller.signal.aborted) {
      markIncomplete('请求已取消。')
      return
    }
    markIncomplete(friendlyNetError(e))
  } finally {
    if (renderRaf) cancelAnimationFrame(renderRaf)
    renderRaf = 0
    if (reader) {
      if (!doneReceived) await reader.cancel().catch(() => {})
      reader.releaseLock()
    }
    if (activeController === controller) activeController = null
    busy.value = false
    if (!disposed) {
      msg.text = full
      if (completed) {
        msg.streaming = false
        if (full) {
          msg.content = full
          msg.html = renderMarkdown(full) // 完成时只渲染一次并缓存
          history.value.push({ role: 'assistant', content: full, at: Date.now() })
          await saveHistory()
        } else {
          msg.error = true
          msg.content = '（AI 没有返回内容，请稍后再试）'
        }
      }
      scrollAfterRender()
    }
  }
}

function onEnter(e) {
  if (e.key === 'Enter' && !e.shiftKey) {
    e.preventDefault()
    send()
  }
}

function useChip(q) {
  if (busy.value || !canChat.value) return
  input.value = q
  send()
}

const CHIPS = [
  { icon: '📝', label: '总结今天作业', q: '帮我总结一下今天的作业' },
  { icon: '📢', label: '班级通知', q: '今天班级有什么通知？' },
  { icon: '🧹', label: '今天值日', q: '今天谁值日？值日安排是什么？' },
  { icon: '📅', label: '复习计划', q: '根据今天的作业和最近的考试，帮我安排一个复习计划' },
]

onMounted(async () => {
  document.addEventListener('click', onDocClick, true)
  document.addEventListener('keydown', onDocKey)
  if (auth.user) await loadHistory()
  try {
    const st = await api.get('/api/ai/status')
    models.value = Array.isArray(st.models) ? st.models : []
    assistantName.value = st.name || 'AI 助手'
    enabled.value = !!st.enabled
    try {
      selectedId.value = localStorage.getItem(mKey()) || ''
    } catch (_) {}
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    statusChecked.value = true
  }
})
onBeforeUnmount(() => {
  disposed = true
  if (activeController) activeController.abort()
  activeController = null
  if (renderRaf) cancelAnimationFrame(renderRaf)
  renderRaf = 0
  busy.value = false
  document.removeEventListener('click', onDocClick, true)
  document.removeEventListener('keydown', onDocKey)
  document.title = '班级门户 · 班级门户'
})
</script>

<template>
  <div class="ai-wrap">
    <div class="ai-head">
      <div class="ai-title">🤖 {{ assistantName }}</div>
      <div class="ai-sub">{{ statusText }}</div>
      <div class="spacer"></div>
      <!-- 模型切换：按钮 + 下拉。只有一个模型时退化成静态标签 -->
      <div v-if="models.length" ref="modelWrapEl" class="ai-model-wrap" :class="{ single: models.length < 2 }">
        <button
          type="button"
          class="ai-model-btn"
          aria-haspopup="listbox"
          :aria-expanded="menuOpen ? 'true' : 'false'"
          :title="models.length < 2 ? '目前只有一个模型可选' : '切换回答使用的模型'"
          @click="onModelBtn"
        >
          <span class="ai-model-ico">🧠</span>
          <span class="ai-model-cur">{{ activeModel ? activeModel.label : '模型' }}</span>
          <span v-if="models.length >= 2" class="ai-model-caret">▾</span>
        </button>
        <div v-if="menuOpen" class="ai-model-menu" role="listbox">
          <button v-for="m in models" :key="m.id" type="button" class="ai-model-item" @click="pickModel(m)">
            <span class="mi-check">{{ m.id === activeModelId ? '✓' : '' }}</span>
            <span class="mi-body">
              <span class="mi-name">
                {{ m.label }}
                <span v-if="m.isDefault" class="mi-def">默认</span>
              </span>
              <span v-if="m.sub" class="mi-sub">{{ m.sub }}</span>
            </span>
          </button>
          <div class="ai-model-foot">选择仅存本机。</div>
        </div>
      </div>
      <button
        v-if="canChat"
        class="btn ghost sm"
        title="清空本机保存的聊天记录（同时重置会话上下文）"
        :disabled="busy"
        @click="clearHistory"
      >
        🗑️ 清空聊天记录
      </button>
    </div>

    <div ref="msgsEl" class="ai-msgs">
      <!-- 空态：未登录 / 未启用 / 欢迎语 -->
      <div v-if="!messages.length && !auth.user" class="ai-empty">🔐 登录后即可使用 AI 助手</div>
      <div v-else-if="!messages.length && statusChecked && !enabled" class="ai-empty">
        😴 AI 助手暂未启用<br />
        <span class="small">请联系管理员开启。</span>
      </div>
      <div v-else-if="!messages.length" class="ai-empty">
        👋 你好，我是{{ assistantName }}<br />
        可以问我作业思路、知识点、翻译、写作建议……<br />
        <span class="small">记录存本机。</span>
      </div>

      <div v-for="(m, idx) in messages" :key="idx" class="ai-row" :class="{ me: m.role === 'user' }">
        <div class="ai-avatar">{{ m.role === 'user' ? '🙋' : '🤖' }}</div>
        <!-- 流式阶段：纯文本 + 光标 -->
        <div v-if="m.streaming" class="ai-bubble">{{ m.text }}<span class="cursor">▌</span></div>
        <!-- 错误气泡：纯文本红色 -->
        <div v-else-if="m.error" class="ai-bubble err">{{ m.content }}</div>
        <!-- 用户消息：纯文本（他想打什么就打什么） -->
        <div v-else-if="m.role === 'user'" class="ai-bubble">{{ m.content }}</div>
        <!-- AI 回复：结束后渲染 Markdown -->
        <div v-else class="ai-bubble md" v-html="m.html || ''"></div>
      </div>
    </div>

    <div v-if="canChat" class="ai-chips">
      <button v-for="c in CHIPS" :key="c.label" class="ai-chip" @click="useChip(c.q)">
        {{ c.icon }} {{ c.label }}
      </button>
    </div>

    <div class="ai-input-row">
      <textarea
        v-model="input"
        :disabled="!canChat"
        placeholder="输入问题，Enter 发送（Shift+Enter 换行）"
        @keydown="onEnter"
      ></textarea>
      <button class="btn primary ai-send" :disabled="!canChat || busy" @click="send">
        {{ busy ? '思考中…' : '发送' }}
      </button>
    </div>
      <div class="ai-foot">
        <div>由 {{ assistantName }} 生成，仅供参考，勿透露隐私。</div>
        <a :href="withBase('/dino')" target="_blank" rel="noopener noreferrer" class="ai-entertainment" @click="openEntertainment">Entertainment(beta)</a>
      </div>
  </div>
</template>

<style scoped>
.ai-wrap {
  max-width: 820px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  height: calc(100vh - 150px);
  min-height: 420px;
}

.ai-head {
  display: flex;
  align-items: center;
  gap: 10px;
  margin-bottom: 12px;
  flex-wrap: wrap;
}

.ai-title {
  font-size: 20px;
  font-weight: 900;
  letter-spacing: 1px;
}

.ai-sub {
  font-size: 12px;
  color: var(--text-dim);
}

/* 聊天窗口 */
.ai-msgs {
  flex: 1;
  overflow-y: auto;
  padding: 18px 14px;
  border: 1px solid var(--line);
  border-radius: 18px;
  background: var(--panel);
  box-shadow: var(--shadow);
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.ai-row {
  display: flex;
  gap: 10px;
  align-items: flex-start;
}

.ai-row.me {
  flex-direction: row-reverse;
}

.ai-avatar {
  flex: 0 0 34px;
  width: 34px;
  height: 34px;
  border-radius: 50%;
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 18px;
  background: var(--active-bg);
}

.ai-bubble {
  max-width: 76%;
  padding: 10px 14px;
  border-radius: 14px;
  font-size: 14.5px;
  line-height: 1.7;
  background: color-mix(in srgb, var(--accent) 7%, var(--panel-solid));
  color: var(--text);
  white-space: pre-wrap;
  word-break: break-word;
  box-shadow: var(--shadow);
}

.ai-row.me .ai-bubble {
  background: var(--accent-grad);
  color: #fff;
}

.ai-bubble.err {
  background: color-mix(in srgb, var(--danger) 12%, var(--panel-solid));
  color: var(--danger);
  border: 1px solid color-mix(in srgb, var(--danger) 35%, var(--line));
}

.cursor {
  display: inline-block;
  color: var(--accent);
  animation: blink 1s step-end infinite;
}

.ai-row.me .cursor {
  color: #fff;
}

@keyframes blink {
  50% {
    opacity: 0;
  }
}

.ai-empty {
  margin: auto;
  text-align: center;
  color: var(--text-dim);
  font-size: 14px;
  line-height: 2;
}

.ai-empty .small {
  font-size: 12px;
}

/* ===== 模型切换 ===== */
.ai-model-wrap {
  position: relative;
}

.ai-model-btn {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  max-width: 240px;
  padding: 7px 12px;
  border-radius: 11px;
  border: 1px solid var(--line);
  background: var(--panel-solid);
  color: var(--text);
  font-size: 13px;
  font-weight: 700;
  font-family: inherit;
  cursor: pointer;
  transition:
    border-color 0.15s,
    box-shadow 0.15s;
}

.ai-model-btn:hover {
  border-color: var(--accent);
}

.ai-model-btn:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 1px;
}

.ai-model-btn[aria-expanded='true'] {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--active-bg);
}

/* 只有一个模型时退化成静态标签，别让人以为点了会有菜单 */
.ai-model-wrap.single .ai-model-btn {
  cursor: default;
}

.ai-model-wrap.single .ai-model-btn:hover {
  border-color: var(--line);
}

.ai-model-ico {
  font-size: 14px;
}

.ai-model-cur {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ai-model-caret {
  font-size: 10px;
  color: var(--text-dim);
  transition: transform 0.15s;
}

.ai-model-btn[aria-expanded='true'] .ai-model-caret {
  transform: rotate(180deg);
}

.ai-model-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  z-index: 40;
  min-width: 240px;
  max-width: min(340px, 88vw);
  max-height: 340px;
  overflow-y: auto;
  background: var(--panel-solid);
  border: 1px solid var(--line);
  border-radius: 14px;
  box-shadow: var(--shadow-lg);
  padding: 6px;
  animation: fade-up 0.16s ease both;
}

.ai-model-item {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  text-align: left;
  padding: 9px 11px;
  border-radius: 10px;
  border: none;
  background: none;
  color: var(--text);
  font-family: inherit;
  cursor: pointer;
}

.ai-model-item:hover {
  background: var(--active-bg);
}

.ai-model-item .mi-check {
  flex: 0 0 14px;
  font-size: 13px;
  color: var(--accent);
  font-weight: 900;
}

.ai-model-item .mi-body {
  min-width: 0;
  flex: 1;
}

.ai-model-item .mi-name {
  font-size: 13.5px;
  font-weight: 700;
  display: flex;
  align-items: center;
  gap: 6px;
}

.ai-model-item .mi-name .mi-def {
  font-size: 10.5px;
  font-weight: 700;
  color: var(--ok);
  background: color-mix(in srgb, var(--ok) 14%, transparent);
  border: 1px solid color-mix(in srgb, var(--ok) 35%, var(--line));
  border-radius: 8px;
  padding: 0 6px;
}

.ai-model-item .mi-sub {
  display: block;
  font-size: 11.5px;
  color: var(--text-dim);
  margin-top: 1px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ai-model-foot {
  font-size: 11.5px;
  color: var(--text-dim);
  padding: 8px 11px 5px;
  margin-top: 4px;
  border-top: 1px solid var(--line);
  line-height: 1.5;
}

@keyframes fade-up {
  from {
    opacity: 0;
    transform: translateY(8px);
  }

  to {
    opacity: 1;
    transform: none;
  }
}

/* ===== AI 回复的 Markdown 渲染结果 ===== */

/* 渲染成 HTML 后不能再吃外面的 pre-wrap，否则块级标签之间会多出空行 */
.ai-bubble.md {
  white-space: normal;
}

.ai-bubble.md > :first-child {
  margin-top: 0;
}

.ai-bubble.md > :last-child {
  margin-bottom: 0;
}

.ai-bubble.md p {
  margin: 7px 0;
}

.ai-bubble.md .md-h {
  margin: 12px 0 6px;
  font-size: 15.5px;
  line-height: 1.5;
}

.ai-bubble.md ul,
.ai-bubble.md ol {
  margin: 6px 0;
  padding-left: 22px;
}

.ai-bubble.md li {
  margin: 3px 0;
}

.ai-bubble.md code {
  background: color-mix(in srgb, var(--accent) 14%, transparent);
  padding: 1px 5px;
  border-radius: 4px;
  font-size: 13px;
  font-family: ui-monospace, Consolas, 'Courier New', monospace;
}

.ai-bubble.md .md-pre {
  position: relative;
  margin: 8px 0;
  padding: 22px 12px 10px;
  border-radius: 10px;
  border: 1px solid var(--line);
  background: var(--panel-solid);
  color: var(--text);
  overflow-x: auto;
  font-size: 13px;
  line-height: 1.6;
}

.ai-bubble.md .md-pre code {
  background: none;
  padding: 0;
  color: inherit;
  font-size: 13px;
}

.ai-bubble.md .md-lang {
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  padding: 3px 12px;
  font-size: 11px;
  color: var(--text-dim);
  background: var(--hover);
  text-transform: lowercase;
}

/* 表格：窄屏可横向滚动，别把气泡撑破 */
.ai-bubble.md .md-tablewrap {
  overflow-x: auto;
  margin: 8px 0;
}

.ai-bubble.md .md-table {
  border-collapse: collapse;
  font-size: 13.5px;
  width: 100%;
}

.ai-bubble.md .md-table th,
.ai-bubble.md .md-table td {
  border: 1px solid var(--line);
  padding: 6px 10px;
  text-align: left;
  vertical-align: top;
  white-space: nowrap; /* 单元格不折行，宽度不够就横向滚动 */
}

.ai-bubble.md .md-table th {
  background: color-mix(in srgb, var(--accent) 12%, transparent);
  font-weight: 700;
}

.ai-bubble.md .md-table tbody tr:nth-child(even) {
  background: color-mix(in srgb, var(--accent) 5%, transparent);
}

.ai-bubble.md .md-quote {
  margin: 8px 0;
  padding: 6px 12px;
  border-left: 3px solid var(--accent);
  background: color-mix(in srgb, var(--accent) 8%, transparent);
  color: var(--text-dim);
  border-radius: 0 8px 8px 0;
}

.ai-bubble.md .md-hr {
  border: none;
  border-top: 1px solid var(--line);
  margin: 12px 0;
}

.ai-bubble.md a {
  color: var(--accent);
}

/* 用户自己的气泡是深色渐变底，链接/代码得用浅色 */
.ai-row.me .ai-bubble.md code {
  background: rgb(255 255 255 / 22%);
  color: #fff;
}

.ai-row.me .ai-bubble.md a {
  color: #fff;
  text-decoration: underline;
}

/* 输入区 */
.ai-input-row {
  display: flex;
  gap: 10px;
  margin-top: 12px;
  align-items: flex-end;
}

.ai-input-row textarea {
  flex: 1;
  resize: none;
  height: 52px;
  max-height: 140px;
  padding: 14px 16px;
  border: 1px solid var(--input-border);
  border-radius: 14px;
  font-size: 14.5px;
  background: var(--input-bg);
  color: var(--text);
  box-shadow: var(--shadow);
  font-family: inherit;
  outline: none;
  transition:
    border-color 0.15s,
    box-shadow 0.15s;
}

.ai-input-row textarea:focus {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--focus-ring);
}

.ai-send {
  flex: 0 0 auto;
  height: 52px;
  padding: 0 26px;
  font-size: 15px;
}

/* 快捷提问 */
.ai-chips {
  display: flex;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: 10px;
}

.ai-chip {
  border: 1px solid var(--line);
  background: var(--panel-solid);
  color: var(--text);
  border-radius: 20px;
  padding: 6px 14px;
  font-size: 13px;
  cursor: pointer;
  font-family: inherit;
  transition: all 0.15s ease;
}

.ai-chip:hover {
  border-color: var(--accent);
  color: var(--accent-strong);
  background: var(--active-bg);
  transform: translateY(-1px);
}

@media (width <= 640px) {
  .ai-chips {
    display: none;
  }

  .ai-wrap {
    height: calc(100vh - 190px);
  }

  .ai-bubble {
    max-width: 86%;
  }

  .ai-send {
    padding: 0 18px;
  }
}

.ai-foot {
  text-align: center;
  font-size: 12px;
  color: var(--text-dim);
  margin-top: 10px;
}

.ai-entertainment {
  display: inline-block;
  margin-top: 4px;
  font-size: 14px;
  color: var(--text-dim);
  text-decoration: none;
}

.ai-entertainment:hover {
  color: var(--accent-strong);
  text-decoration: underline;
}
</style>
