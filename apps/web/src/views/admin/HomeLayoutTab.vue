<script setup>
// 主页布局：拖动排序 + 显隐开关 + 文字块/链接块增删改 + 班级标题。
// 对应 legacy 的 HomeLayoutTab（AdminView--qWGfZWL.js）。
import { ref, computed, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

// 内置块的名字（key → 展示名）。key 拼错了就当没有这个块。
const BUILTIN = {
  homework: '📝 作业',
  birthday: '🎂 生日',
  duty: '🧹 值日生',
  notices: '📢 公告',
  countdown: '⏳ 倒计时',
  progress: '📅 学期进度',
  greeting: '👋 问候语',
  weather: '🌤️ 天气',
}
// 所有内置块（判定「哪些内置块不在当前布局里」的基准）
const ALL_KEYS = ['greeting', 'countdown', 'progress', 'weather', 'birthday', 'homework', 'duty', 'notices']

const blocks = ref([])
const classTitle = ref('')
const loading = ref(true)
const loaded = ref(false)
const msg = ref('')
const saving = ref(false)

// ---------- 拖动排序 ----------
const dragIndex = ref(-1) // 正在拖的行
const overIndex = ref(-1) // 当前插入位（拖动过程中实时改数组）

let seq = 0
function newId() {
  seq += 1
  return 'new-' + Date.now() + '-' + seq
}

/** 服务端可能塞进未知 type / 未知 key 的块，这里统一过滤成前端认得的形状 */
function normalize(list) {
  return (Array.isArray(list) ? list : [])
    .filter((b) =>
      b.type === 'builtin'
        ? Object.prototype.hasOwnProperty.call(BUILTIN, String(b.key || ''))
        : b.type === 'text' || b.type === 'link',
    )
    .map((b) => ({
      id: b.id || '',
      type: b.type,
      key: b.key || '',
      hidden: b.hidden === true,
      title: b.title || '',
      text: b.text || '',
      url: b.url || '',
      desc: b.desc || '',
    }))
}

async function load() {
  loading.value = true
  msg.value = ''
  try {
    const r = await api.get('/api/home-layout')
    blocks.value = normalize(r.blocks)
    classTitle.value = r.classTitle || ''
    loaded.value = true
  } catch (e) {
    loaded.value = false
    msg.value = e.message
  } finally {
    loading.value = false
  }
}
onMounted(load)

/**
 * 拖到第 index 行上时实时换位：把正在拖的块摘出来，插到目标行的上半 / 下半。
 * 指针落在行的下半部分 = 放到这行后面。
 */
function onDragOver(index, ev) {
  if (overIndex.value < 0 || overIndex.value === index) return
  ev.preventDefault()
  const rect = ev.currentTarget.getBoundingClientRect()
  const below = ev.clientY > rect.top + rect.height / 2
  const list = blocks.value
  const moved = list.splice(overIndex.value, 1)[0]
  // 摘掉被拖的块之后，目标的实际下标要跟着挪
  const target = index - (overIndex.value < index ? 1 : 0)
  const at = below ? target + 1 : target
  list.splice(at, 0, moved)
  overIndex.value = at
}
function onDragStart(index) {
  overIndex.value = index
}
function onDragEnd() {
  overIndex.value = -1
  dragIndex.value = -1
}

// ---------- 增删 ----------
function addBlock(type) {
  blocks.value.push({
    id: newId(),
    type,
    key: '',
    hidden: false,
    title: '',
    text: '',
    url: '',
    desc: '',
  })
}
async function removeBlock(index) {
  const ok = await ui.confirm('删除这个块？保存后主页上就没有它了。', true)
  if (!ok) return
  blocks.value.splice(index, 1)
}

/** 当前布局里缺的内置块（可能是误删，可以一键加回） */
const missingBuiltins = computed(() => {
  const used = new Set(blocks.value.filter((b) => b.type === 'builtin').map((b) => b.key))
  return ALL_KEYS.filter((k) => !used.has(k))
})
function addBuiltin(key) {
  blocks.value.push({
    id: newId(),
    type: 'builtin',
    key,
    hidden: false,
    title: '',
    text: '',
    url: '',
    desc: '',
  })
}

function blockName(b) {
  if (b.type === 'builtin') return BUILTIN[b.key]
  const t = (b.title || '').trim()
  return t || (b.type === 'link' ? '未命名链接' : '未命名文字块')
}

// ---------- 保存 ----------
async function save() {
  if (!loaded.value) {
    msg.value = '主页布局尚未读取成功，请重新进入后再保存'
    return
  }
  msg.value = ''
  // 全空的块不提交（内置块永远保留）
  const list = blocks.value.filter(
    (b) => b.type === 'builtin' || b.title.trim() || (b.text || '').trim() || (b.url || '').trim(),
  )
  for (const b of list) {
    if (b.type !== 'link') continue
    if (!b.title.trim()) {
      msg.value = '链接块要有标题（主页上靠它说明这个链接是什么）。'
      return
    }
    if (!/^https?:\/\//i.test((b.url || '').trim())) {
      msg.value = `链接「${b.title.trim()}」的地址要以 http:// 或 https:// 开头。`
      return
    }
  }
  const payload = list.map((b) => {
    const base = { id: b.id || '', type: b.type, hidden: !!b.hidden }
    if (b.type === 'builtin') return { ...base, key: b.key }
    if (b.type === 'text') return { ...base, title: b.title.trim(), text: b.text.trim() }
    return { ...base, title: b.title.trim(), url: b.url.trim(), desc: b.desc.trim() }
  })
  saving.value = true
  msg.value = '保存中…'
  try {
    const r = await api.put('/api/home-layout', { blocks: payload, classTitle: classTitle.value.trim() })
    blocks.value = normalize(r && Array.isArray(r.blocks) ? r.blocks : payload)
    msg.value = '✓ 已保存，主页即时生效'
    ui.toast('主页布局已保存')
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
    <div class="section-title">布局</div>

    <div class="field">
      <label>班级标题（侧边栏顶部）</label>
      <input v-model="classTitle" class="input" maxlength="24" placeholder="例如：我的班级" />
    </div>

    <div class="tip">
      主页内容按此顺序排列。拖左侧把手调序，关掉「显示」即隐藏。<br />
      内置块内容自动生成，不能删；文字块与链接块可自由增删改。保存后即时生效。
    </div>

    <!-- 缺的内置块：可能是误删，可以加回来 -->
    <div v-if="missingBuiltins.length" class="missing">
      这 {{ missingBuiltins.length }} 个内置块不在当前布局里（可能是误删）：
      <div class="back-row">
        <button
          v-for="k in missingBuiltins"
          :key="k"
          class="btn sm"
          @click="addBuiltin(k)"
        >
          ＋ 加回「{{ BUILTIN[k] }}」
        </button>
      </div>
      <div class="muted small">加回后排最后，可拖动调整。</div>
    </div>

    <div v-if="loading" class="card center">加载中…</div>
    <div v-else class="hb-list">
      <div
        v-for="(b, i) in blocks"
        :key="b.id || 'k' + i"
        class="hb-row"
        :class="{ 'hb-off': b.hidden, dragging: overIndex === i }"
        :draggable="dragIndex === i"
        @dragstart="onDragStart(i)"
        @dragover="onDragOver(i, $event)"
        @drop.prevent
        @dragend="onDragEnd"
      >
        <div class="hb-handle" title="按住拖动排序" @mousedown="dragIndex = i">≡</div>
        <div class="hb-main">
          <div class="hb-rowhead">
            <span class="hb-name">{{ blockName(b) }}</span>
            <span class="hb-kind">{{ b.type === 'builtin' ? '内置块' : b.type === 'text' ? '文字块' : '链接块' }}</span>
            <label class="hb-vis">
              <!-- 显隐是反向语义：勾上 = 显示，所以不能用 v-model（必须是成员表达式） -->
              <input type="checkbox" :checked="!b.hidden" @change="b.hidden = !$event.target.checked" />
              显示
            </label>
            <button v-if="b.type !== 'builtin'" class="btn danger sm" @click="removeBlock(i)">删除</button>
          </div>

          <!-- 内置块：内容自动生成 -->
          <div v-if="b.type === 'builtin'" class="hb-fixed">内容自动生成，不可删除或修改。</div>

          <!-- 文字块 -->
          <div v-else-if="b.type === 'text'" class="hb-grid">
            <div>
              <label>标题</label>
              <input v-model="b.title" class="input" maxlength="30" placeholder="如：今日提醒" />
            </div>
            <div>
              <label>内容（换行会原样显示）</label>
              <textarea v-model="b.text" class="textarea" rows="2" maxlength="500" placeholder="如：明天带实验服"></textarea>
            </div>
          </div>

          <!-- 链接块 -->
          <div v-else class="hb-grid">
            <div>
              <label>标题</label>
              <input v-model="b.title" class="input" maxlength="30" placeholder="如：班级共享盘" />
            </div>
            <div>
              <label>链接（http:// 或 https:// 开头）</label>
              <input v-model="b.url" class="input" maxlength="500" placeholder="https://..." />
            </div>
            <div>
              <label>说明（可选）</label>
              <input v-model="b.desc" class="input" maxlength="200" placeholder="如：课件和资料" />
            </div>
          </div>
        </div>
      </div>
    </div>

    <div class="add-row">
      <button class="btn ghost" @click="addBlock('text')">＋ 添加文字块</button>
      <button class="btn ghost" @click="addBlock('link')">＋ 添加链接块</button>
    </div>

    <button class="btn primary wide" :disabled="saving || !loaded" @click="save">保存主页布局</button>
    <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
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

.missing {
  font-size: 13px;
  color: var(--text-dim);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  margin-bottom: 12px;
}

.back-row {
  margin-top: 8px;
}

.small {
  font-size: 12px;
  margin-top: 8px;
}

.center {
  text-align: center;
  padding: 20px 0;
}

.hb-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.hb-row {
  display: flex;
  gap: 10px;
  align-items: flex-start;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--panel);
  padding: 10px 12px;
}

.hb-row.dragging {
  opacity: 0.55;
  border-style: dashed;
}

.hb-row.hb-off {
  background: var(--hover);
}



.hb-handle {
  flex: 0 0 auto;
  cursor: grab;
  user-select: none;
  padding: 2px 4px;
  font-size: 18px;
  line-height: 1.1;
  color: var(--text-dim);
  letter-spacing: -2px;
}

.hb-handle:active {
  cursor: grabbing;
}

.hb-main {
  flex: 1;
  min-width: 0;
}

.hb-rowhead {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.hb-name {
  font-weight: 800;
  font-size: 14px;
}

.hb-row.hb-off .hb-name {
  color: var(--text-dim);
}

.hb-kind {
  font-size: 11px;
  color: var(--text-dim);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 1px 7px;
}

.hb-vis {
  display: flex;
  align-items: center;
  gap: 5px;
  margin-left: auto;
  font-size: 12.5px;
  font-weight: 700;
  color: var(--text-dim);
  cursor: pointer;
  user-select: none;
}

.hb-vis input {
  width: auto;
  margin: 0;
  cursor: pointer;
}

.hb-grid {
  display: grid;
  grid-template-columns: 1fr;
  gap: 8px;
  margin-top: 9px;
}

.hb-grid label {
  font-size: 11.5px;
  color: var(--text-dim);
}

.hb-fixed {
  font-size: 12.5px;
  color: var(--text-dim);
  margin-top: 6px;
}

.add-row {
  margin-top: 12px;
}

.btn.wide {
  width: 100%;
  margin-top: 14px;
}

.msg {
  margin-top: 10px;
  font-size: 13px;
  color: var(--danger);
}

.msg.ok {
  color: var(--ok);
}

.field {
  margin-bottom: 12px;
}
</style>
