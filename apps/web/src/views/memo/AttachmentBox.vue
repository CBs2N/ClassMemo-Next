<script setup>
// 附件区：图片点开是页内灯箱、文件点一下直接下载（都不开新标签页）。
// 管理员可删（×）；超管可调保留期（⏱，默认保留 3 天，'never'=永久）。
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import { api, withBase } from '../../api/client'
import { useUiStore } from '../../stores/ui'
import BaseModal from '../../components/BaseModal.vue'

const props = defineProps({
  date: { type: String, required: true },
  subject: { type: String, required: true },
  attachments: { type: Array, default: () => [] },
  isAdmin: { type: Boolean, default: false },
  isSuper: { type: Boolean, default: false },
  reload: { type: Function, default: null }, // 变更后重新拉当天备忘录
})
const ui = useUiStore()

const lightbox = ref(null) // {url, name}
const expTarget = ref(null) // 正在改保留期的附件
const expValue = ref('')
const expBusy = ref(false)

const DOC_ICONS = {
  pdf: '📕', doc: '📄', docx: '📄', xls: '📊', xlsx: '📊',
  ppt: '📽️', pptx: '📽️', txt: '📃', md: '📃', zip: '🗜️', '7z': '🗜️', rar: '🗜️',
}
function attIcon(a) {
  if ((a.kind || 'image') === 'image') return '🖼️'
  const ext = (a.name || '').split('.').pop().toLowerCase()
  return DOC_ICONS[ext] || '📎'
}
function fmtSize(n) {
  if (!n && n !== 0) return ''
  return n > 1024 * 1024 ? (n / 1024 / 1024).toFixed(1) + 'MB' : Math.max(1, Math.round(n / 1024)) + 'KB'
}
function attUrl(a) {
  return withBase(`/api/attachments/${encodeURIComponent(props.date)}/${encodeURIComponent(props.subject)}/${encodeURIComponent(a.id)}`)
}
function expText(a) {
  if (a.expiresAt === 'never') return '永久保留'
  return a.expiresAt ? `到期 ${a.expiresAt}` : ''
}
function meta(a) {
  return [fmtSize(a.size), a.by || '', expText(a)].filter(Boolean).join(' · ')
}
function shortName(name) {
  return name && name.length > 12 ? name.slice(0, 12) + '…' : name || ''
}

function onKey(e) {
  if (e.key === 'Escape') lightbox.value = null
}

async function del(a) {
  if (!(await ui.confirm('确定删除这个附件吗？', true))) return
  try {
    await api.del(`/api/attachments/${encodeURIComponent(props.date)}/${encodeURIComponent(props.subject)}/${encodeURIComponent(a.id)}`)
    ui.toast('附件已删除', 'ok')
    if (props.reload) await props.reload()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}

function openExp(a) {
  expTarget.value = a
  expValue.value = a.expiresAt === 'never' ? 'never' : a.expiresAt || ''
}
async function saveExp() {
  const t = String(expValue.value || '').trim()
  if (t !== 'never' && !/^\d{4}-\d{2}-\d{2}$/.test(t)) {
    ui.toast('格式：YYYY-MM-DD 或 never', 'err')
    return
  }
  expBusy.value = true
  try {
    await api.patch(`/api/attachments/${encodeURIComponent(props.date)}/${encodeURIComponent(props.subject)}/${encodeURIComponent(expTarget.value.id)}`, { expiresAt: t })
    ui.toast('保留期限已更新 ✓', 'ok')
    expTarget.value = null
    if (props.reload) await props.reload()
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    expBusy.value = false
  }
}

const hasAtt = computed(() => props.attachments.length > 0)

onMounted(() => window.addEventListener('keydown', onKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <div v-if="hasAtt" class="att-box">
    <div class="att-title">📎 附件</div>
    <div class="att-list">
      <div v-for="a in attachments" :key="a.id" class="att-cell">
        <!-- 图片：页内灯箱；文件：download 直接下载 -->
        <a
          v-if="(a.kind || 'image') === 'image'"
          :href="attUrl(a)"
          class="att-img-link"
          :title="a.name"
          @click.prevent="lightbox = { url: attUrl(a), name: a.name }"
        >
          <img :src="attUrl(a)" :alt="a.name" class="att-thumb" loading="lazy" />
        </a>
        <a v-else :href="attUrl(a)" :download="a.name" class="att-doc">
          <span class="att-doc-ico">{{ attIcon(a) }}</span>
          <span class="att-doc-name" :title="a.name">{{ a.name }}</span>
          <span class="att-doc-meta">{{ meta(a) }}</span>
        </a>
        <div v-if="(a.kind || 'image') === 'image'" class="att-img-meta">
          {{ shortName(a.name) }}<br /><span class="dim">{{ meta(a) }}</span>
        </div>
        <button v-if="isSuper" class="att-exp" title="调整保留期限（超管）" @click="openExp(a)">⏱</button>
        <button v-if="isSuper" class="att-del" title="删除附件（超管）" @click="del(a)">×</button>
      </div>
    </div>

    <!-- 图片灯箱：点任意处/Esc 关闭 -->
    <Teleport to="body">
      <div v-if="lightbox" class="lightbox" @click="lightbox = null">
        <img :src="lightbox.url" :alt="lightbox.name" />
        <div class="lb-name">{{ lightbox.name }}</div>
      </div>
    </Teleport>

    <!-- 保留期编辑（超管） -->
    <BaseModal :model-value="!!expTarget" title="⏱ 调整保留期限" width="420px" @update:model-value="expTarget = null">
      <div class="field">
        <label>到期日期（YYYY-MM-DD；never = 永久）</label>
        <input v-model="expValue" class="input" placeholder="如 2026-11-13 或 never" />
      </div>
      <template #footer>
        <button class="btn ghost" @click="expTarget = null">取消</button>
        <button class="btn primary" :disabled="expBusy" @click="saveExp">保存</button>
      </template>
    </BaseModal>
  </div>
</template>

<style scoped>
.att-box {
  margin-top: 14px;
}

.att-title {
  font-size: 13px;
  font-weight: 700;
  color: var(--text-dim);
  margin-bottom: 8px;
}

.att-list {
  display: flex;
  gap: 10px;
  flex-wrap: wrap;
}

.att-cell {
  position: relative;
}

.att-thumb {
  width: 110px;
  height: 110px;
  object-fit: cover;
  border-radius: 12px;
  border: 1px solid var(--line);
  display: block;
  cursor: zoom-in;
}

.att-img-meta {
  font-size: 11.5px;
  line-height: 1.4;
  max-width: 110px;
  margin-top: 2px;
  word-break: break-all;
}

.dim {
  color: var(--text-dim);
}

.att-doc {
  display: flex;
  flex-direction: column;
  gap: 2px;
  width: 150px;
  padding: 10px 12px;
  border: 1px solid var(--line);
  border-radius: 12px;
  background: var(--hover);
  color: var(--text);
  text-decoration: none;
}

.att-doc:hover {
  border-color: var(--accent);
  text-decoration: none;
}

.att-doc-ico {
  font-size: 22px;
}

.att-doc-name {
  font-size: 12.5px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.att-doc-meta {
  font-size: 11px;
  color: var(--text-dim);
}

.att-del,
.att-exp {
  position: absolute;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  border: none;
  color: #fff;
  cursor: pointer;
  line-height: 1;
  padding: 0;
  display: grid;
  place-items: center;
  box-shadow: var(--shadow);
}

.att-del {
  top: -6px;
  right: -6px;
  background: var(--danger);
  font-size: 13px;
}

.att-exp {
  top: -6px;
  left: -6px;
  background: var(--accent);
  font-size: 11px;
}

.lightbox {
  position: fixed;
  inset: 0;
  z-index: 400;
  background: rgb(0 0 0 / 86%);
  display: grid;
  place-items: center;
  cursor: zoom-out;
  padding: 24px;
}

.lightbox img {
  max-width: 100%;
  max-height: 88vh;
  border-radius: 8px;
  box-shadow: 0 10px 40px rgb(0 0 0 / 50%);
}

.lb-name {
  position: absolute;
  bottom: 18px;
  left: 0;
  right: 0;
  text-align: center;
  color: rgb(255 255 255 / 85%);
  font-size: 13px;
}
</style>
