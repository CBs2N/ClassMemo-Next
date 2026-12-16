<script setup>
// 学科详情模态：查看态（逐项打勾）/ 编辑态（一项一卡 + 富文本工具栏）。
// 附件、长作业、历史版本、复制都在这一层。编辑权限 roleLevel≥1（由父层控制入口，这里兜底提示）。
import { ref, computed, nextTick, watch, onMounted, onBeforeUnmount } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'
import { rtLines, memoTextLines } from '../../utils/richtext'
import { subjectIcon } from './subjects'
import { stripPreview, parseItems, flattenItem, hasText, uploadWithProgress, copyText } from './richtext-utils'
import BaseModal from '../../components/BaseModal.vue'
import AttachmentBox from './AttachmentBox.vue'

const props = defineProps({
  subject: { type: String, required: true },
  memo: { type: Object, default: () => ({}) }, // {content,last_editor,last_edit_time,attachments}
  date: { type: String, required: true }, // 当前查看日期
  todayDate: { type: String, default: '' },
  longHws: { type: Array, default: () => [] },
  doneStore: { type: Object, required: true },
  isAdmin: { type: Boolean, default: false },
  isSuper: { type: Boolean, default: false },
  reload: { type: Function, required: true }, // 重新拉当天备忘录（附件增删后刷新）
  syncSubject: { type: Function, required: true }, // 逐项→整科双向同步 + 上报
})
const emit = defineEmits(['close', 'saved', 'restored', 'checked', 'long-changed', 'open-long-panel'])
const ui = useUiStore()

// 富文本工具栏色板（旧版口径：6 色文字 + 5 色高亮 + 自定义）
const COLORS = ['#1f2733', '#e74c5e', '#2bb673', '#4f7cff', '#f5a623', '#9b59f6']
const HIGHLIGHTS = ['#fff3a0', '#bff0a0', '#ffc0d6', '#c5d8ff', '#ffd9b0']

const editing = ref(false)
const saving = ref(false)
let operationVersion = 0
let saveController = null
const items = ref([]) // 编辑态卡片：[{id, html}]
let itemSeq = 0
const itemEls = ref([])
const activeEl = ref(null)
const itemCount = ref(0)

const fileEl = ref(null)
const histOpen = ref(false)
const histList = ref(null)
const histErr = ref('')
const lhContentEls = new Map()
const dueDraft = ref({})
let editRev = 0
let savedContent = ''

const lines = computed(() => rtLines(props.memo?.content || ''))
const lhList = computed(() => props.longHws.filter((h) => h.subject === props.subject))
const titleText = computed(() => `${subjectIcon(props.subject)} ${props.subject}${editing.value ? ' *' : ''}`)
const metaText = computed(() =>
  props.memo?.last_edit_time ? `最近编辑：${props.memo.last_edit_time} · 编辑人：${props.memo.last_editor || '—'}` : '最近编辑：—'
)
const statusLine = computed(() => `共 ${itemCount.value} 项作业 · 空白项不会保存`)

/* ---------- 查看态打勾 ---------- */
function itemKey(i) {
  return `${props.date}/${props.subject}/${i}`
}
function isItemDone(i) {
  return !!props.doneStore.done[itemKey(i)] || (!!props.doneStore.done[`${props.date}/${props.subject}`] && !props.doneStore.checkedItemIndexes(props.date, props.subject).length)
}
function toggleItem(i) {
  if (props.doneStore.done[`${props.date}/${props.subject}`] && !props.doneStore.checkedItemIndexes(props.date, props.subject).length) {
    lines.value.forEach((_, j) => { props.doneStore.done[itemKey(j)] = true })
  }
  const key = itemKey(i)
  if (props.doneStore.done[key]) delete props.doneStore.done[key]
  else props.doneStore.done[key] = true
  props.doneStore.saveDone()
  props.syncSubject(props.subject) // 全部项完成 → 学科卡片也标记完成（顺带上报服务端）
  emit('checked')
}

function remainDays(due) {
  return Math.round((Date.parse(`${due}T00:00:00`) - Date.parse(`${props.todayDate}T00:00:00`)) / 86400000)
}

/* ---------- 长作业（详情内本学科列表；打勾按账号隔离，同每日作业一套接口） ---------- */
function toggleLong(id) {
  const key = `long/${id}`
  if (props.doneStore.done[key]) delete props.doneStore.done[key]
  else props.doneStore.done[key] = true
  props.doneStore.saveDone()
  props.doneStore.markLongPending(props.date, id)
  props.doneStore.queueFlush(props.date)
  const hw = props.longHws.find((h) => h.id === id)
  ui.toast(props.doneStore.done[key] ? `长作业「${hw ? hw.subject : ''}」已完成 🎉` : '已取消长作业完成', props.doneStore.done[key] ? 'ok' : 'info')
  emit('checked')
}
async function delLong(id) {
  if (!(await ui.confirm('确定删除这条长作业吗？', true))) return
  try {
    await api.del(`/api/long-homeworks/${id}`)
    ui.toast('长作业已删除', 'ok')
    emit('long-changed')
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}
function setLhEl(id, el) {
  if (el) lhContentEls.set(id, el)
  else lhContentEls.delete(id)
}
/* 长作业编辑走 PATCH 原位更新，保留 id、创建信息和用户的完成状态。 */
function collectLongHwEdits() {
  const out = []
  for (const hw of lhList.value) {
    const el = lhContentEls.get(hw.id)
    if (!el) continue
    const text = (el.innerHTML.includes('<') ? el.innerText ?? el.textContent : el.textContent).trim()
    const due = dueDraft.value[hw.id] ?? hw.due
    if (!text) throw new Error('长作业内容不能为空')
    if (Array.from(text).length > 500) throw new Error('长作业内容不能超过 500 字')
    if (!due || due < props.todayDate) throw new Error('请选择今天或以后的截止日期')
    const changes = {}
    if (text !== hw.content) changes.content = text
    if (due !== hw.due) changes.due = due
    if (Object.keys(changes).length) out.push({ id: hw.id, changes })
  }
  return out
}

/* ---------- 编辑态：一项一卡 ---------- */
function setItemEl(el, i) {
  if (el) itemEls.value[i] = el
}
function focusCard(el) {
  el.focus()
  try {
    const r = document.createRange()
    r.selectNodeContents(el)
    r.collapse(false)
    const s = window.getSelection()
    s.removeAllRanges()
    s.addRange(r)
  } catch {
    /* 选区失败不影响输入 */
  }
}
function updateCount() {
  itemCount.value = items.value.filter((_, i) => {
    const el = itemEls.value[i]
    return el && hasText(flattenItem(el.innerHTML))
  }).length
}
function enterEdit() {
  if (saving.value || uploading.value.active) return
  editing.value = true
  histOpen.value = false
  const parsed = parseItems(props.memo?.content || '')
  editRev = props.memo?.rev ?? 0
  savedContent = parsed.map((h) => `<div>${flattenItem(h).trim()}</div>`).join('')
  dueDraft.value = {}
  items.value = (parsed.length ? parsed : ['']).map((html) => ({ id: ++itemSeq, html }))
  itemEls.value = []
  nextTick(() => {
    updateCount()
    if (itemEls.value[0]) focusCard(itemEls.value[0])
  })
}
function onItemKeydown(e, i) {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault()
    addAfter(i)
  }
}
function addAfter(i) {
  items.value.splice(i + 1, 0, { id: ++itemSeq, html: '' })
  nextTick(() => {
    if (itemEls.value[i + 1]) focusCard(itemEls.value[i + 1])
    updateCount()
  })
}
function delItem(i) {
  items.value.splice(i, 1)
  if (!items.value.length) items.value = [{ id: ++itemSeq, html: '' }]
  nextTick(updateCount)
}
function collectItems() {
  return items.value
    .map((_, i) => {
      const el = itemEls.value[i]
      return el ? flattenItem(el.innerHTML).trim() : ''
    })
    .filter(hasText)
}

/* ---------- 富文本工具（execCommand，作用于当前聚焦卡片选区） ---------- */
function focusEditor() {
  let el = activeEl.value
  if (!el || !document.body.contains(el)) el = itemEls.value[0]
  if (el) el.focus()
  return el
}
function applyColor(color) {
  if (!focusEditor()) return
  try {
    document.execCommand('styleWithCSS', false, true)
    document.execCommand('foreColor', false, color)
  } catch {
    ui.toast('当前浏览器不支持文字颜色', 'err')
  }
}
function applyHighlight(color) {
  if (!focusEditor()) return
  try {
    document.execCommand('styleWithCSS', false, true)
    try {
      document.execCommand('hiliteColor', false, color)
    } catch {
      document.execCommand('backColor', false, color)
    }
  } catch {
    ui.toast('当前浏览器不支持高亮', 'err')
  }
}

/* ---------- 保存 / 取消 ---------- */
function isCurrentOperation(version, date, subject) {
  return operationVersion === version && props.date === date && props.subject === subject
}
function cancelSave() {
  saveController?.abort()
  saveController = null
  saving.value = false
}
async function save() {
  if (saving.value) return
  if (uploading.value.active) {
    ui.toast('附件上传中，请等待上传完成或取消后再保存', 'info')
    return
  }
  saving.value = true // 首次 await 前上锁，双击不会重复创建长作业
  const controller = new AbortController()
  const { signal } = controller
  saveController = controller
  const version = operationVersion
  const { date, subject } = props
  // 一项一行（<div>），与统计的「行数=条数」完全对应
  let written = false
  try {
    const content = collectItems().map((h) => `<div>${h}</div>`).join('')
    const lhwEdits = collectLongHwEdits()
    if (content !== savedContent) {
      const result = await api.post('/api/memo', { date, subject, content, rev: editRev }, { signal })
      if (signal.aborted || !isCurrentOperation(version, date, subject)) return
      editRev = result.rev
      savedContent = content
      written = true
      histOpen.value = false
    }
    for (const e of lhwEdits) {
      await api.patch(`/api/long-homeworks/${e.id}`, e.changes, { signal })
      written = true
      if (signal.aborted || !isCurrentOperation(version, date, subject)) return
    }
    ui.toast(lhwEdits.length ? `保存成功 ✓（含 ${lhwEdits.length} 条长作业）` : '保存成功 ✓', 'ok')
    emit('saved', subject)
  } catch (e) {
    if (!signal.aborted && isCurrentOperation(version, date, subject)) {
      ui.toast(written ? `部分内容已保存，长作业保存失败：${e.message}` : e.message, 'err')
      if (written) {
        emit('long-changed')
        await props.reload().catch((err) => ui.toast(err.message, 'err'))
      }
    }
  } finally {
    if (saveController === controller) {
      saveController = null
      saving.value = false
    }
  }
}
function cancel() {
  operationVersion++
  cancelSave()
  cancelUploads()
  editing.value = false
  histOpen.value = false
  activeEl.value = null
}

/* ---------- 附件上传（多选串行批量，上传中保留编辑草稿） ---------- */
const uploading = ref({ active: false, index: 0, total: 0, name: '', percent: 0 })
let uploadController = null
let currentUpload = null
function cancelUploads() {
  uploadController?.abort()
  uploadController = null
  currentUpload?.abort()
  currentUpload = null
  uploading.value.active = false
}
const totalPercent = computed(() => {
  const u = uploading.value
  if (!u.total) return 0
  return Math.min(100, Math.round(((u.index - 1 + u.percent / 100) / u.total) * 100))
})
function pickFile() {
  if (uploading.value.active || saving.value) return
  fileEl.value && fileEl.value.click()
}
async function onFile(e) {
  const files = Array.from(e.target.files || [])
  e.target.value = ''
  if (!files.length || uploading.value.active) return
  await uploadAttachments(files)
}
async function uploadAttachments(files) {
  if (!files.length || uploading.value.active) return
  if (saving.value) {
    ui.toast('正在保存，请等待保存完成后再上传附件', 'info')
    return
  }
  /* 上传成功后要重拉数据、重建编辑器，未保存的编辑会被冲掉：先抓草稿，重建后填回去并提醒保存 */
  const wasEditing = editing.value
  const draft = wasEditing ? collectItems() : null
  const version = operationVersion
  const { date, subject } = props
  const controller = new AbortController()
  const { signal } = controller
  uploadController = controller
  if (wasEditing) document.activeElement?.blur?.()
  const u = uploading.value
  u.active = true
  u.total = files.length
  u.index = 0
  u.name = ''
  u.percent = 0
  let okCount = 0
  const errors = [] // {name, message}：单文件失败提示沿用原文案，多文件汇总用文件名
  try {
    for (let i = 0; i < files.length; i++) {
      if (signal.aborted) return // 关闭/卸载后不继续批次
      const file = files[i]
      u.index = i + 1
      u.name = file.name
      u.percent = 0
      const ext = (file.name || '').split('.').pop().toLowerCase()
      const isImage = ['jpg', 'jpeg', 'png', 'gif', 'webp'].includes(ext)
      const max = isImage ? 10 * 1024 * 1024 : 100 * 1024 * 1024
      if (file.size > max) {
        errors.push({ name: file.name, message: `${isImage ? '图片' : '文件'}不能超过 ${isImage ? 10 : 100}MB` })
        continue // 超限跳过，继续其余文件
      }
      try {
        const fd = new FormData()
        fd.append('date', date)
        fd.append('subject', subject)
        fd.append('file', file)
        currentUpload = uploadWithProgress(
          '/api/attachments',
          fd,
          (p) => {
            if (!signal.aborted) u.percent = p
          },
          { signal }
        )
        await currentUpload
        currentUpload = null
        if (signal.aborted) return
        okCount++
      } catch (err) {
        currentUpload = null
        if (signal.aborted || err.name === 'AbortError') return
        errors.push({ name: file.name, message: err.message })
      }
    }
    if (signal.aborted) return
    const failCount = files.length - okCount
    if (!okCount) {
      ui.toast(
        files.length === 1 ? errors[0]?.message || '附件上传失败' : `附件上传失败 ${failCount} 个：${errors.map((x) => x.name).join('、')}`,
        'err'
      )
      return // 无成功文件：不重载、不动草稿
    }
    ui.toast(
      files.length === 1
        ? '附件已上传 ✓（默认保留 3 天）'
        : `附件上传完成：成功 ${okCount} 个${failCount ? `，失败 ${failCount} 个` : ''}（默认保留 3 天）`,
      failCount ? 'info' : 'ok'
    )
    await props.reload()
    if (signal.aborted || !isCurrentOperation(version, date, subject) || !wasEditing) return
    // 切换目标/取消/卸载后，旧上传的回调不得重建当前编辑器。
    editing.value = true
    items.value = (draft.length ? draft : ['']).map((html) => ({ id: ++itemSeq, html }))
    itemEls.value = []
    nextTick(updateCount)
    ui.toast('附件传好了，你刚才编辑的内容还在 —— 记得点「保存」', 'info')
  } finally {
    currentUpload = null
    if (uploadController === controller) {
      uploadController = null
      u.active = false
    }
  }
}

/* ---------- 历史版本（编辑态） ---------- */
async function openHistory() {
  histOpen.value = true
  histList.value = null
  histErr.value = ''
  try {
    const r = await api.get(`/api/memo-history?date=${encodeURIComponent(props.date)}&subject=${encodeURIComponent(props.subject)}`)
    histList.value = r.history || []
  } catch (e) {
    histErr.value = e.message
  }
}
async function restore(i) {
  if (saving.value || uploading.value.active) return
  const version = operationVersion
  const { date, subject } = props
  if (!(await ui.confirm('确定恢复到这个版本吗？当前内容会被替换（原内容仍会留在历史里）。'))) return
  if (!isCurrentOperation(version, date, subject)) return
  saving.value = true
  const controller = new AbortController()
  saveController = controller
  try {
    await api.post('/api/memo-history/restore', { date, subject, index: i, rev: editRev }, { signal: controller.signal })
    if (controller.signal.aborted || !isCurrentOperation(version, date, subject)) return
    ui.toast('已恢复 ✓', 'ok')
    histOpen.value = false
    editing.value = false
    emit('restored', subject)
  } catch (e) {
    if (!controller.signal.aborted && isCurrentOperation(version, date, subject)) ui.toast(e.message, 'err')
  } finally {
    if (saveController === controller) {
      saveController = null
      saving.value = false
    }
  }
}

/* ---------- 复制纯文本 ---------- */
async function copyMemoText() {
  const ls = memoTextLines(props.memo?.content || '')
  const head = `【${props.subject}】${props.date}`
  const text = ls.length ? `${head}\n` + ls.map((l, i) => `${i + 1}. ${l}`).join('\n') : `${head}\n（暂无作业）`
  ui.toast((await copyText(text)) ? '已复制到剪贴板 ✓' : '复制失败，请手动选择复制', 'ok')
}

/* ---------- 关闭 / 切换目标 ---------- */
watch(
  () => [props.date, props.subject],
  () => {
    operationVersion++
    cancelSave()
    cancelUploads()
    editing.value = false
    histOpen.value = false
    activeEl.value = null
    itemEls.value = []
  },
  { flush: 'sync' }
)
function tryClose(v) {
  if (v !== false) return
  if (editing.value) return // 编辑中不响应遮罩/Esc，防误触丢草稿
  emit('close')
}
function onKey(e) {
  if (e.key === 'Escape' && !editing.value) emit('close')
}
onMounted(() => document.addEventListener('keydown', onKey))
onBeforeUnmount(() => {
  operationVersion++
  cancelSave()
  cancelUploads()
  document.removeEventListener('keydown', onKey)
})
</script>

<template>
  <BaseModal :model-value="true" :title="titleText" width="760px" @update:model-value="tryClose">
    <!-- 编辑工具栏（编辑模式显示） -->
    <div v-if="editing" class="toolbar" :inert="uploading.active || saving">
      <div class="group">
        <label>文字颜色</label>
        <div class="swatches">
          <button
            v-for="c in COLORS"
            :key="'c' + c"
            type="button"
            class="swatch"
            :style="{ background: c }"
            title="文字颜色"
            @mousedown.prevent
            @click="applyColor(c)"
          ></button>
        </div>
        <input type="color" title="自定义颜色" @input="applyColor($event.target.value)" />
      </div>
      <div class="tool-divider"></div>
      <div class="group">
        <label>高亮</label>
        <div class="swatches">
          <button
            v-for="c in HIGHLIGHTS"
            :key="'h' + c"
            type="button"
            class="swatch"
            :style="{ background: c }"
            title="高亮"
            @mousedown.prevent
            @click="applyHighlight(c)"
          ></button>
        </div>
        <input type="color" title="自定义高亮" @input="applyHighlight($event.target.value)" />
      </div>
      <div class="tool-divider"></div>
      <div class="group tools">
        <button type="button" class="btn ghost sm" @click="addAfter(items.length - 1)">＋ 新增作业</button>
        <button
          type="button"
          class="btn ghost sm"
          title="上传图片（≤10MB）或文档/压缩包（≤100MB），可多选，默认保留 3 天"
          :disabled="uploading.active"
          @click="pickFile"
        >
          📎 附件
        </button>
        <input
          ref="fileEl"
          type="file"
          hidden
          multiple
          accept=".jpg,.jpeg,.png,.gif,.webp,.pdf,.doc,.docx,.xls,.xlsx,.ppt,.pptx,.txt,.md,.zip,.7z,.rar"
          @change="onFile"
        />
      </div>
    </div>

    <!-- 查看态：逐项卡片 + 打勾 -->
    <div v-if="!editing" class="memo-view">
      <div v-for="(it, i) in lines" :key="i" class="view-item" :class="{ 'is-done': isItemDone(i) }">
        <button
          type="button"
          class="view-check"
          :class="{ checked: isItemDone(i) }"
          :title="isItemDone(i) ? '取消完成' : '标记完成'"
          @click="toggleItem(i)"
        >
          {{ isItemDone(i) ? '✓' : '' }}
        </button>
        <div class="view-text" v-html="it.html"></div>
      </div>
      <div v-if="!lines.length" class="empty-text">暂无作业内容</div>
    </div>

    <!-- 编辑态：一项一卡（刻意排在长作业之前：当天作业是「今天要做的事」） -->
    <div v-else class="memo-items" :inert="uploading.active || saving">
      <div v-for="(it, i) in items" :key="it.id" class="item-card">
        <span class="item-num">{{ i + 1 }}</span>
        <div
          class="item-content"
          contenteditable="true"
          :ref="(el) => setItemEl(el, i)"
          v-html="it.html"
          @focus="activeEl = $event.target"
          @keydown="onItemKeydown($event, i)"
          @input="updateCount"
        ></div>
        <button type="button" class="item-del" title="删除此作业" @click="delItem(i)">×</button>
      </div>
      <div class="item-count">{{ statusLine }}</div>
    </div>

    <!-- 本学科长作业 -->
    <div v-if="lhList.length || isAdmin" class="lh-box" :inert="uploading.active || saving">
      <div class="lh-head">
        <span>📌 本学科长作业</span>
        <button v-if="isAdmin" type="button" class="btn ghost sm" :disabled="saving || uploading.active" @click="emit('open-long-panel', subject)">＋长作业</button>
      </div>
      <div class="lh-list">
        <div v-for="hw in lhList" :key="hw.id" class="lh-item" :class="{ 'is-done': !editing && doneStore.done[`long/${hw.id}`] }">
          <div class="lh-main">
            <template v-if="editing">
              <div
                class="item-content lh-edit"
                contenteditable="true"
                :ref="(el) => setLhEl(hw.id, el)"
                v-text="hw.content"
              ></div>
              <div class="lh-meta">
                📌 长作业 · 截止
                <input type="date" class="lh-due" :min="todayDate" :value="dueDraft[hw.id] ?? hw.due" @input="dueDraft[hw.id] = $event.target.value" />
                ·
                <span v-if="dueDraft[hw.id] !== ''" :class="{ urgent: remainDays(dueDraft[hw.id] ?? hw.due) === 0 }">
                  {{ remainDays(dueDraft[hw.id] ?? hw.due) === 0 ? '今天截止' : `剩 ${remainDays(dueDraft[hw.id] ?? hw.due)} 天` }}
                </span>
              </div>
            </template>
            <template v-else>
              <div class="lh-text">{{ hw.content }}</div>
              <div class="lh-meta">
                📌 长作业 · 截止 {{ hw.due }} ·
                <span :class="{ urgent: remainDays(hw.due) === 0 }">
                  {{ remainDays(hw.due) === 0 ? '今天截止' : `剩 ${remainDays(hw.due)} 天` }}
                </span>
              </div>
            </template>
          </div>
          <button v-if="editing && isAdmin" type="button" class="btn danger sm" :disabled="saving || uploading.active" @click="delLong(hw.id)">删除</button>
          <button
            v-if="!editing"
            type="button"
            class="view-check lh-check"
            :class="{ checked: doneStore.done[`long/${hw.id}`] }"
            :title="doneStore.done[`long/${hw.id}`] ? '取消完成' : '标记完成'"
            @click="toggleLong(hw.id)"
          >
            {{ doneStore.done[`long/${hw.id}`] ? '✓' : '' }}
          </button>
        </div>
      </div>
    </div>

    <!-- 附件批量上传进度（总进度 + 第 i/N 个 + 当前文件名与百分比） -->
    <div v-if="uploading.active" class="upload-progress" data-uploading="true">
      <div class="upload-progress-text">
        正在上传第 {{ uploading.index }}/{{ uploading.total }} 个：{{ uploading.name }}（{{ uploading.percent }}%）
      </div>
      <div class="upload-progress-bar">
        <div class="upload-progress-fill" :style="{ width: totalPercent + '%' }"></div>
      </div>
      <div class="upload-progress-total">总进度 {{ totalPercent }}%</div>
      <button type="button" class="btn ghost sm upload-cancel" @click="cancelUploads">取消上传</button>
    </div>

    <!-- 附件（查看态/编辑态都列出，删除按钮按权限） -->
    <AttachmentBox
      :date="date"
      :subject="subject"
      :attachments="memo?.attachments || []"
      :is-admin="isAdmin"
      :is-super="isSuper"
      :reload="reload"
    />

    <!-- 历史版本（编辑态） -->
    <div v-if="histOpen" class="hist-panel">
      <div class="hist-head">
        <b>🕘 历史版本（点「恢复」可回滚）</b>
        <button type="button" class="btn ghost sm" @click="histOpen = false">✕</button>
      </div>
      <div class="hist-list">
        <div v-if="histErr" class="hist-err">{{ histErr }}</div>
        <div v-else-if="histList === null" class="hist-muted">加载中…</div>
        <div v-else-if="!histList.length" class="hist-muted">暂无历史版本</div>
        <div v-for="(h, i) in histList || []" :key="i" class="hist-item">
          <div class="hist-meta">{{ h.time || '' }} · {{ h.editor || '' }}</div>
          <div class="hist-preview" v-html="stripPreview(h.content) || '（空）'"></div>
          <button type="button" class="btn primary sm" @click="restore(i)">恢复此版本</button>
        </div>
      </div>
    </div>

    <template #footer>
      <div class="foot">
        <span class="meta">{{ metaText }}</span>
        <span class="spacer"></span>
        <template v-if="!editing">
          <button type="button" class="btn ghost" title="复制本页作业为纯文本" @click="copyMemoText">📋 复制</button>
          <button v-if="isAdmin" type="button" class="btn" @click="enterEdit">✏️ 编辑</button>
        </template>
        <template v-else>
          <button type="button" class="btn ghost" title="查看/恢复历史版本" @click="openHistory">🕘 历史</button>
          <button type="button" class="btn primary" :disabled="saving || uploading.active" @click="save">💾 保存</button>
          <button type="button" class="btn ghost" @click="cancel">取消</button>
        </template>
      </div>
    </template>
  </BaseModal>
</template>

<style scoped>
/* ---------- 工具栏 ---------- */
.toolbar {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
  padding: 8px 10px;
  margin-bottom: 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  background: var(--hover);
}

.group {
  display: flex;
  align-items: center;
  gap: 6px;
}

.group label {
  font-size: 12px;
  color: var(--text-dim);
}

.tool-divider {
  width: 1px;
  height: 22px;
  background: var(--line);
}

.swatches {
  display: flex;
  gap: 4px;
}

.swatch {
  width: 18px;
  height: 18px;
  border-radius: 5px;
  border: 1px solid var(--line);
  cursor: pointer;
  padding: 0;
}

.swatch:hover {
  transform: scale(1.15);
}

.group input[type='color'] {
  width: 30px;
  height: 24px;
  border: none;
  background: none;
  padding: 0;
  cursor: pointer;
}

/* ---------- 查看态 ---------- */
.memo-view {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.view-item {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  background: var(--panel);
  transition: border-color 0.15s ease, background 0.15s ease;
}

.view-item.is-done {
  border-color: var(--ok);
  background: color-mix(in srgb, var(--ok) 8%, var(--panel));
}



.view-text {
  flex: 1;
  min-width: 0;
  line-height: 1.7;
  word-break: break-word;
}

.view-item.is-done .view-text {
  text-decoration: line-through;
  color: var(--text-dim);
}

.view-check {
  flex-shrink: 0;
  width: 24px;
  height: 24px;
  border-radius: 50%;

  /* 未选中也必须清晰可见：深灰描边 + 实底，避免白底弹窗上隐形 */
  border: 2px solid color-mix(in srgb, var(--text) 32%, transparent);
  background: var(--panel-solid);
  color: #fff;
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
  display: grid;
  place-items: center;
  padding: 0;
  transition: all 0.15s ease;
}

.view-check:hover {
  border-color: var(--ok);
}

.view-check.checked {
  background: var(--ok);
  border-color: var(--ok);
}

.empty-text {
  padding: 26px 0;
  text-align: center;
  color: var(--text-dim);
  font-style: italic;
}

/* ---------- 编辑态卡片 ---------- */
.memo-items {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.item-card {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 8px 10px;
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  background: var(--panel);
}

.item-card:focus-within {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--focus-ring);
}

.item-num {
  min-width: 20px;
  text-align: right;
  color: var(--text-dim);
  font-size: 13px;
  font-weight: 700;
  line-height: 1.8;
}

.item-content {
  flex: 1;
  min-width: 0;
  outline: none;
  min-height: 22px;
  line-height: 1.7;
  word-break: break-word;
}

.item-del {
  border: none;
  background: transparent;
  color: var(--danger);
  font-size: 16px;
  cursor: pointer;
  line-height: 1;
  padding: 2px 4px;
  border-radius: 6px;
}

.item-del:hover {
  background: color-mix(in srgb, var(--danger) 12%, transparent);
}

.item-count {
  font-size: 12.5px;
  color: var(--text-dim);
  padding: 2px 2px 0;
}

/* ---------- 长作业 ---------- */
.lh-box {
  margin-top: 14px;
}

.lh-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
  font-size: 13px;
  font-weight: 700;
  color: var(--text-dim);
}

.lh-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.lh-item {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding: 10px 12px;

  /* 未完成：浅橙底块，与卡片/首页的长作业一致 */
  border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
  border-radius: var(--radius-sm);
  background: color-mix(in srgb, var(--warn) 10%, var(--panel-solid));
}

.lh-item.is-done {
  /* 完成态与当天作业统一：绿底 + 绿框 + 划线 */
  border-color: var(--ok);
  background: color-mix(in srgb, var(--ok) 10%, var(--panel-solid));
}



.lh-main {
  flex: 1;
  min-width: 0;
}

.lh-text {
  white-space: pre-wrap;
  word-break: break-word;
  line-height: 1.7;
}

.lh-item.is-done .lh-text {
  text-decoration: line-through;
  color: var(--text-dim);
}

.lh-edit {
  font-size: 14.5px;
  min-height: 22px;
}

.lh-meta {
  font-size: 12px;
  color: var(--text-dim);
  margin-top: 4px;
}

.lh-meta .urgent {
  color: var(--danger);
  font-weight: 700;
}

.lh-due {
  font-size: 12px;
  padding: 1px 4px;
  border: 1px solid var(--input-border);
  border-radius: 6px;
  background: var(--input-bg);
  color: var(--text);
}

.lh-check {
  align-self: center;
}

/* ---------- 历史版本 ---------- */
.hist-panel {
  margin-top: 14px;
  border-top: 1px solid var(--line);
  padding-top: 10px;
}

.hist-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 8px;
  font-size: 14px;
}

.hist-list {
  max-height: 240px;
  overflow: auto;
}

.hist-item {
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  margin-bottom: 8px;
  background: var(--panel);
}

.hist-meta {
  font-size: 12px;
  color: var(--text-dim);
  margin-bottom: 6px;
}

.hist-preview {
  font-size: 13px;
  max-height: 70px;
  overflow: hidden;
  line-height: 1.6;
  margin-bottom: 8px;
}

.hist-muted {
  color: var(--text-dim);
  font-size: 13px;
  padding: 6px 0;
}

.hist-err {
  color: var(--danger);
  font-size: 13px;
  padding: 6px 0;
}

/* ---------- 底部操作栏 ---------- */
.foot {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
  width: 100%;
}

.foot .meta {
  font-size: 12px;
  color: var(--text-dim);
}

/* ---------- 附件批量上传进度 ---------- */
.upload-progress {
  margin-top: 12px;
  padding: 10px 12px;
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  background: var(--hover);
}

.upload-progress-text {
  font-size: 12.5px;
  color: var(--text-dim);
  margin-bottom: 6px;
  word-break: break-all;
}

.upload-progress-bar {
  height: 8px;
  border-radius: 4px;
  background: color-mix(in srgb, var(--text) 12%, transparent);
  overflow: hidden;
}

.upload-progress-fill {
  height: 100%;
  border-radius: 4px;
  background: var(--accent);
  transition: width 0.15s ease;
}

.upload-progress-total {
  margin-top: 6px;
  font-size: 12px;
  color: var(--text-dim);
  text-align: right;
}
</style>
