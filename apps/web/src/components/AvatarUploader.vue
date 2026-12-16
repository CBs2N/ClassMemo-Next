<script setup>
// 头像上传：点顶栏头像 → 选图 → 超限自动压缩 → 上传。
// 服务端没有 /api/me/avatar 时（老服务端），api 客户端会降级存到本机（IndexedDB）。
import { ref, computed, watch, onBeforeUnmount, nextTick } from 'vue'
import BaseModal from './BaseModal.vue'
import { api, withBase } from '../api/client'
import { useAuthStore } from '../stores/auth'
import { useUiStore } from '../stores/ui'

const props = defineProps({
  size: { type: Number, default: 40 },
  round: { type: Boolean, default: false },
})
const auth = useAuthStore()
const ui = useUiStore()

const open = ref(false)
const busy = ref(false)
const file = ref(null) // 压缩后的待上传文件
const previewUrl = ref('') // 本地预览（blob URL）
const note = ref('')
const fileRef = ref(null)

const avatarUrl = computed(() => withBase(auth.user?.avatar || ''))
const suffixes = { 'image/jpeg': 'jpg', 'image/png': 'png', 'image/webp': 'webp', 'image/gif': 'gif' }
let selection = 0
/** 没有头像时显示姓名/学号的第一个字 */
const letter = computed(() =>
  (auth.user?.displayName || auth.user?.username || '?').slice(0, 1),
)

function revokePreview() {
  if (previewUrl.value && previewUrl.value.startsWith('blob:')) URL.revokeObjectURL(previewUrl.value)
}
watch(open, (v) => {
  selection++
  revokePreview()
  previewUrl.value = ''
  file.value = null
  if (v) {
    note.value = ''
    nextTick(() => fileRef.value && fileRef.value.focus())
  }
})
onBeforeUnmount(() => {
  selection++
  revokePreview()
})

/** 读成 Image（用于量尺寸） */
function loadImage(fileObj) {
  return new Promise((resolve, reject) => {
    const url = URL.createObjectURL(fileObj)
    const img = new Image()
    img.onload = () => {
      URL.revokeObjectURL(url)
      resolve(img)
    }
    img.onerror = () => {
      URL.revokeObjectURL(url)
      reject(new Error('图片读取失败，换一张试试'))
    }
    img.src = url
  })
}

/** canvas 导出 JPEG blob */
function toBlob(canvas, quality) {
  return new Promise((resolve) => canvas.toBlob(resolve, 'image/jpeg', quality))
}

/** 压到 1MB 以内：先按最长边缩，再逐档降质量 */
async function compress(fileObj, max = 512) {
  if (fileObj.type && !/^image\//.test(fileObj.type) && fileObj.type !== 'application/octet-stream') throw new Error('请选择图片文件')
  const LIMIT = 1024 * 1024
  const img = await loadImage(fileObj)
  const w = img.naturalWidth || img.width
  const h = img.naturalHeight || img.height
  const longest = Math.max(w, h)
  if (fileObj.size <= LIMIT && longest <= 1024 && suffixes[fileObj.type]) return fileObj
  let side = Math.min(longest, max)
  for (;;) {
    const scale = side / longest
    const cw = Math.max(1, Math.round(w * scale))
    const ch = Math.max(1, Math.round(h * scale))
    const canvas = document.createElement('canvas')
    canvas.width = cw
    canvas.height = ch
    const ctx = canvas.getContext('2d')
    ctx.fillStyle = '#ffffff'
    ctx.fillRect(0, 0, cw, ch)
    ctx.drawImage(img, 0, 0, cw, ch)
    for (let q = 0.9; q >= 0.4; q -= 0.1) {
      const blob = await toBlob(canvas, q)
      if (blob && blob.size <= LIMIT) return blob
    }
    if (side <= 96) {
      const blob = await toBlob(canvas, 0.4)
      if (!blob) throw new Error('图片压缩失败')
      if (blob.size > LIMIT) throw new Error('图片过大，压缩后仍超过 1MB，请换一张')
      return blob
    }
    side = Math.max(96, Math.round(side * 0.8))
  }
}

async function onFileChange(e) {
  const picked = e.target.files && e.target.files[0]
  if (!picked || busy.value) return
  const current = ++selection
  revokePreview()
  previewUrl.value = ''
  file.value = null
  busy.value = true
  note.value = ''
  try {
    const out = await compress(picked)
    if (current !== selection) return
    previewUrl.value = URL.createObjectURL(out)
    file.value = out
    const kb = Math.max(1, Math.round(out.size / 1024))
    note.value = `已就绪：${kb}KB${out === picked ? '（原图未压缩）' : '（已自动压缩）'}`
  } catch (err) {
    if (current === selection) note.value = err.message || '图片处理失败'
  } finally {
    busy.value = false
    if (fileRef.value) fileRef.value.value = ''
  }
}

async function save() {
  if (!file.value || busy.value || !auth.user) return
  const username = auth.user.username
  const current = selection
  busy.value = true
  try {
    const fd = new FormData()
    fd.append('file', file.value, `avatar.${suffixes[file.value.type]}`)
    const res = await api.upload('/api/me/avatar', fd, { avatarUser: auth.user })
    if (auth.user?.username !== username) return
    auth.setUser({ ...auth.user, avatar: res.user.avatar })
    ui.toast(res.localOnly ? '服务器不支持头像，已仅保存到本机' : '头像已更新', 'ok')
    if (current === selection) open.value = false
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div class="avatar-wrap">
    <button
      class="avatar"
      :class="{ round: props.round, tiny: props.size < 34 }"
      :style="{ width: props.size + 'px', height: props.size + 'px' }"
      title="点击更换头像"
      @click="open = true"
    >
      <img v-if="avatarUrl" :src="avatarUrl" alt="我的头像" />
      <span v-else class="letter">{{ letter }}</span>
      <span class="cam">📷</span>
    </button>

    <BaseModal v-model="open" title="更换头像" width="400px">
      <div class="body">
        <div class="preview">
          <img v-if="previewUrl" :src="previewUrl" alt="头像预览" />
          <span v-else class="letter big">{{ letter }}</span>
        </div>
        <p class="tip">jpg / png / webp / gif，≤1MB，超限自动压缩。</p>
        <input ref="fileRef" type="file" accept="image/*" hidden @change="onFileChange" />
        <button class="btn" :disabled="busy" @click="fileRef.click()">选择图片</button>
        <p v-if="note" class="note">{{ note }}</p>
      </div>
      <template #footer>
        <button class="btn ghost" @click="open = false">取消</button>
        <button class="btn primary" :disabled="!file || busy" @click="save">
          {{ busy ? '上传中…' : '保存' }}
        </button>
      </template>
    </BaseModal>
  </div>
</template>

<style scoped>
.avatar-wrap {
  display: inline-flex;
}

.avatar {
  position: relative;
  border: none;
  padding: 0;
  border-radius: 12px;
  overflow: hidden;
  cursor: pointer;
  background: var(--accent-grad);
  color: #fff;
  display: grid;
  place-items: center;
  flex-shrink: 0;
}

.avatar.round {
  border-radius: 50%;
}



.avatar img {
  width: 100%;
  height: 100%;
  object-fit: cover;
  display: block;
}

.letter {
  font-weight: 800;
  font-size: 16px;
  line-height: 1;
}

.cam {
  position: absolute;
  inset: auto 0 0;
  font-size: 11px;
  background: rgb(0 0 0 / 45%);
  opacity: 0;
  transition: opacity 0.15s;
  line-height: 1.5;
}

.avatar.tiny .cam {
  display: none;
}

.avatar:hover .cam {
  opacity: 1;
}

.body {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
}

.preview {
  width: 120px;
  height: 120px;
  border-radius: 16px;
  overflow: hidden;
  background: var(--accent-grad);
  display: grid;
  place-items: center;
}

.preview img {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.letter.big {
  font-size: 44px;
}

.tip,
.note {
  margin: 0;
  font-size: 12.5px;
  color: var(--text-dim);
  text-align: center;
}

.note {
  color: var(--accent-strong);
}
</style>
