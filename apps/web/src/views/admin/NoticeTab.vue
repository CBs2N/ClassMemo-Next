<script setup>
// 公告管理：发布（标题≤100/正文≤2000/过期日/三级级别）+ 逐个附件上传（失败不影响公告）
// + 已发列表（含过期标记）+ 删除。
import { ref, inject, computed, onMounted, onBeforeUnmount } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'
import { plainText } from '../../utils/richtext'
import { uploadWithProgress } from '../memo/richtext-utils'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

const list = ref([])
const loading = ref(true)
const form = ref({ title: '', content: '', expiresAt: '', level: 'normal' })
const filesRef = ref(null)
const publishing = ref(false)
const upload = ref({ active: false, index: 0, total: 0, name: '', percent: 0 })
const uploadError = ref('')
const FILE_ACCEPT = '.jpg,.jpeg,.png,.gif,.webp,.pdf,.doc,.docx,.xls,.xlsx,.ppt,.pptx,.txt,.md,.zip,.7z,.rar'
const totalPercent = computed(() => {
  const u = upload.value
  if (!u.total) return 0
  return Math.min(100, Math.round(((u.index - 1 + u.percent / 100) / u.total) * 100))
})
let uploadController = null
let currentUpload = null
function cancelPendingUpload() {
  uploadController?.abort()
  uploadController = null
  currentUpload?.abort()
  currentUpload = null
  upload.value.active = false
}
onBeforeUnmount(cancelPendingUpload)

async function load() {
  loading.value = true
  try {
    const r = await api.get('/api/announcements')
    list.value = r.announcements || []
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    loading.value = false
  }
}
onMounted(load)

function levelTag(lv) {
  if (lv === 'urgent') return { cls: 'err', text: '紧急' }
  if (lv === 'important') return { cls: 'warn', text: '重要' }
  return null
}

/** 作者 / 时间 / 过期：有值才拼，避免出现行首孤立的点 */
function metaText(a) {
  const parts = []
  if (a.createdBy) parts.push(a.createdBy)
  if (a.created_at) parts.push(a.created_at)
  parts.push(a.expiresAt ? a.expiresAt + ' 后过期' : '永久')
  return parts.join(' · ')
}

function validateFiles(files) {
  const allowed = new Set(FILE_ACCEPT.split(','))
  for (const file of files) {
    const ext = `.${(file.name || '').split('.').pop()?.toLowerCase() || ''}`
    const image = ['.jpg', '.jpeg', '.png', '.gif', '.webp'].includes(ext)
    const max = image ? 10 * 1024 * 1024 : 100 * 1024 * 1024
    if (!allowed.has(ext)) return `${file.name}：不支持的文件类型`
    if (file.size > max) return `${file.name}：${image ? '图片' : '文件'}不能超过 ${image ? 10 : 100}MB`
  }
  return ''
}

async function publish() {
  if (publishing.value) return
  cancelPendingUpload() // 新一轮发布前清掉任何遗留请求
  const f = form.value
  if (!f.title.trim()) {
    ui.toast('标题不能为空', 'err')
    return
  }
  const files = filesRef.value?.files ? [...filesRef.value.files] : []
  uploadError.value = validateFiles(files)
  if (uploadError.value) {
    ui.toast(uploadError.value, 'err')
    return
  }
  const controller = new AbortController()
  const { signal } = controller
  uploadController = controller
  let announcementCreated = false
  publishing.value = true
  try {
    const r = await api.post(
      '/api/announcements',
      {
        title: f.title.trim(),
        content: f.content.trim(),
        expiresAt: f.expiresAt,
        level: f.level,
      },
      { signal }
    )
    announcementCreated = true
    if (signal.aborted) return
    // 附件逐个上传（发布成功后再传，失败不影响公告本身）
    const ann = r.announcement
    // POST 已成功，立即清空发布表单，避免附件中止/失败时误把同一公告再次发布。
    form.value = { title: '', content: '', expiresAt: '', level: 'normal' }
    if (filesRef.value) filesRef.value.value = ''
    if (ann && files.length) {
      let okN = 0
      const errors = []
      upload.value = { active: true, index: 0, total: files.length, name: '', percent: 0 }
      for (let i = 0; i < files.length; i++) {
        if (signal.aborted) break
        const file = files[i]
        upload.value.index = i + 1
        upload.value.name = file.name
        upload.value.percent = 0
        const fd = new FormData()
        fd.append('file', file)
        try {
          currentUpload = uploadWithProgress(
            `/api/announcements/${ann.id}/attachments`,
            fd,
            (p) => {
              if (!signal.aborted) upload.value.percent = p
            },
            { signal }
          )
          await currentUpload
          currentUpload = null
          if (signal.aborted) break
          okN++
        } catch (e) {
          currentUpload = null
          if (signal.aborted || e.name === 'AbortError') break
          errors.push(`${file.name}：${e.message}`)
        }
      }
      const failN = errors.length
      uploadError.value = failN
        ? `公告已发布；以下附件上传失败，请勿重复发布公告：${errors.join('；')}`
        : ''
      if (signal.aborted) {
        ui.toast('已取消剩余附件上传，公告已保留；请勿重复发布', 'info')
        await load()
        bumpSaved()
        return
      }
      ui.toast(`公告已发布${okN ? `，附件 ${okN} 个已上传` : ''}${failN ? `（${failN} 个失败）` : ''}`, failN ? 'info' : 'ok')
    } else {
      ui.toast('公告已发布')
    }
    await load()
    if (signal.aborted) return
    bumpSaved()
  } catch (e) {
    if (signal.aborted || e.name === 'AbortError') return
    ui.toast(
      announcementCreated
        ? `公告已发布，但后续操作未完成，请勿重复发布：${e.message}`
        : `发布结果未确认，请刷新公告列表确认是否已创建；确认前请勿重复发布：${e.message}`,
      'err',
    )
  } finally {
    currentUpload = null
    if (uploadController === controller) uploadController = null
    publishing.value = false
    upload.value.active = false
  }
}

async function remove(a) {
  const ok = await ui.confirm('确定删除这条公告？（其附件会一并删除）', true)
  if (!ok) return
  try {
    await api.del(`/api/announcements/${a.id}`)
    ui.toast('已删除')
    await load()
    bumpSaved()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}
</script>

<template>
  <div :data-publishing="publishing">
    <div class="section-title">公告</div>
    <div class="card form">
      <div class="tip">
        公告显示在主页，点开看详情；过期次日隐藏（留空永久）。<br />
        <b>紧急</b>公告红色高亮，并在下次打开主页时弹一次。
      </div>
      <div class="field">
        <label>标题</label>
        <input v-model="form.title" class="input" maxlength="100" placeholder="如：明天运动会，7:20 操场集合" />
      </div>
      <div class="field">
        <label>内容（可选）</label>
        <textarea v-model="form.content" class="textarea" rows="3" maxlength="2000" placeholder="补充说明…"></textarea>
      </div>
      <div class="field">
        <label>级别</label>
        <select v-model="form.level" class="select">
          <option value="normal">通知（默认）</option>
          <option value="important">重要</option>
          <option value="urgent">紧急</option>
        </select>
      </div>
      <div class="field">
        <label>过期日期（可选）</label>
        <input v-model="form.expiresAt" type="date" class="input" />
      </div>
      <div class="field">
        <label>附件（图片 ≤10MB，文件 ≤100MB，可多选）</label>
        <input ref="filesRef" type="file" multiple :accept="FILE_ACCEPT" class="input file" />
      </div>
      <div v-if="upload.active" class="upload-progress" data-uploading="true">
        <div class="muted">附件上传中：第 {{ upload.index }}/{{ upload.total }} 个 · {{ upload.name }} · {{ upload.percent }}%</div>
        <div class="bar"><div class="bar-inner" :style="{ width: totalPercent + '%' }"></div></div>
        <div class="muted total">总进度 {{ totalPercent }}%</div>
        <button type="button" class="btn ghost sm upload-cancel" @click="cancelPendingUpload">取消剩余上传</button>
      </div>
      <div v-if="uploadError" class="upload-error">{{ uploadError }}</div>
      <button class="btn primary wide" :disabled="publishing" @click="publish">
        {{ publishing ? '发布中…' : '发布公告' }}
      </button>
    </div>

    <div class="section-title list-title">已发布公告</div>
    <div v-if="loading" class="card muted center">加载中…</div>
    <div v-else-if="!list.length" class="card muted center">暂无公告</div>
    <div v-for="a in list" :key="a.id" class="card item">
      <div class="item-title">
        <span v-if="levelTag(a.level)" class="tag" :class="levelTag(a.level).cls">{{ levelTag(a.level).text }}</span>
        {{ a.title }}
        <span v-if="(a.attachments || []).length" class="tag">📎 {{ a.attachments.length }}</span>
        <span v-if="!a.active" class="tag dim">已过期</span>
      </div>
      <div v-if="a.content" class="item-content">{{ plainText(a.content) }}</div>
      <div v-if="(a.attachments || []).length" class="muted atts">
        附件：{{ a.attachments.map((x) => x.name).join('、') }}
      </div>
      <div class="muted meta">
        {{ metaText(a) }}
      </div>
      <button class="btn danger sm del" @click="remove(a)">删除</button>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
}

.list-title {
  margin-top: 24px;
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

.field {
  margin-bottom: 12px;
}

.file {
  font-size: 13px;
  padding: 7px 10px;
}

.btn.wide {
  width: 100%;
}

.upload-progress {
  margin-bottom: 12px;
  font-size: 12.5px;
}

.upload-progress .bar {
  margin-top: 6px;
  height: 6px;
  background: var(--hover);
  border-radius: 3px;
  overflow: hidden;
}

.upload-progress .bar-inner {
  height: 100%;
  background: var(--accent);
  transition: width 0.15s;
}

.upload-progress .total {
  margin-top: 6px;
  text-align: right;
}

.upload-cancel {
  margin-top: 8px;
}

.upload-error {
  margin: 8px 0 12px;
  color: var(--err, #e5484d);
  font-size: 12.5px;
  overflow-wrap: anywhere;
}

.center {
  text-align: center;
}

.item {
  margin-bottom: 12px;
}

.item-title {
  font-weight: 700;
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.item-content {
  margin-top: 6px;
  font-size: 13.5px;
  white-space: pre-wrap;
  word-break: break-word;
}

.atts {
  margin-top: 4px;
  font-size: 12px;
}

.meta {
  margin-top: 6px;
  font-size: 12.5px;
}

.del {
  margin-top: 8px;
}

.tag.dim {
  background: var(--hover);
  color: var(--text-dim);
}
</style>
