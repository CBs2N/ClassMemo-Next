<script setup>
// 公告详情模态：全文 + 附件（图片点开灯箱、文件直接下载）+ 管理员删附件 + meta。
import { computed } from 'vue'
import AnnModal from './AnnModal.vue'
import { annAttUrl, annLevel, ANN_LEVELS, docIcon, fmtSize } from './notices'
import { rtLines } from '../../utils/richtext'

const props = defineProps({
  modelValue: { type: Boolean, default: false },
  announcement: { type: Object, default: null },
  admin: { type: Boolean, default: false }, // roleLevel≥1 才能删附件
})
const emit = defineEmits(['update:modelValue', 'delete-att', 'show-image'])

const a = computed(() => props.announcement)
const level = computed(() => (a.value ? annLevel(a.value) : 'normal'))
const atts = computed(() => (a.value && a.value.attachments) || [])
// 公告正文存的是富文本：按行拆开渲染，才不会把 <div> 当字面量显示出来
const contentLines = computed(() => (a.value ? rtLines(a.value.content || '') : []))
/** 作者/时间/过期：有值才拼，去掉行首孤立的点 */
const metaText = computed(() => {
  const x = a.value
  if (!x) return ''
  const parts = []
  if (x.createdBy) parts.push(x.createdBy)
  if (x.created_at) parts.push(x.created_at)
  if (x.expiresAt) parts.push(x.expiresAt + ' 后过期')
  return parts.join(' · ')
})

function imgClick(att) {
  emit('show-image', { src: annAttUrl(a.value, att.id), name: att.name })
}
// 老数据可能没有 kind 字段，按旧版口径默认当图片
function isImg(att) {
  return (att.kind || 'image') === 'image'
}
</script>

<template>
  <AnnModal
    :model-value="modelValue"
    :level="level"
    :title="a ? a.title : ''"
    @update:model-value="emit('update:modelValue', $event)"
  >
    <div v-if="a">
      <div v-if="level !== 'normal'" class="row" style="margin-bottom: 10px">
        <span class="lv-tag" :class="level">{{ ANN_LEVELS[level].label }}</span>
      </div>
      <div v-if="contentLines.length" class="ann-content">
        <div v-for="(line, i) in contentLines" :key="i" v-html="line.html"></div>
      </div>

      <template v-if="atts.length">
        <div class="atts-title">📎 附件</div>
        <div class="atts">
          <div v-for="att in atts" :key="att.id" class="att" :class="isImg(att) ? 'att-img' : 'att-file'">
            <a
              v-if="isImg(att)"
              class="img-link"
              :href="annAttUrl(a, att.id)"
              @click.prevent="imgClick(att)"
            >
              <img :src="annAttUrl(a, att.id)" :alt="att.name" loading="lazy" referrerpolicy="no-referrer" />
            </a>
            <a v-else class="file-link" :href="annAttUrl(a, att.id)" download>
              <span class="file-ico">{{ docIcon(att.name) }}</span>
              <span class="file-info"><b>{{ att.name }}</b><br /><span class="dim">{{ fmtSize(att.size) }} · 点击下载</span></span>
            </a>
            <div v-if="isImg(att)" class="att-name">{{ att.name }}<br /><span class="dim">{{ fmtSize(att.size) }}</span></div>
            <button v-if="admin" class="att-del" title="删除附件" @click.stop="emit('delete-att', att)">×</button>
          </div>
        </div>
      </template>
      <div v-else class="dim no-att">这条公告没有附件</div>
    </div>

    <template #footer>
      <span v-if="a" class="dim">{{ metaText }}</span>
    </template>
  </AnnModal>
</template>

<style scoped>
.ann-content {
  word-break: break-word;
  font-size: 14.5px;
  line-height: 1.8;
  color: var(--text);
}
.atts-title {
  font-size: 13px;
  font-weight: 700;
  color: var(--text-dim);
  margin: 16px 0 8px;
}
.atts {
  display: flex;
  gap: 12px;
  flex-wrap: wrap;
}
.att {
  position: relative;
}
.att-img {
  width: 132px;
}
.att-img img {
  width: 132px;
  height: 132px;
  object-fit: cover;
  border-radius: 12px;
  border: 1px solid var(--line);
  display: block;
}
.img-link {
  display: block;
  cursor: zoom-in;
}
.att-name {
  font-size: 12px;
  margin-top: 4px;
  text-align: center;
  word-break: break-all;
  color: var(--text);
}
.file-link {
  display: flex;
  gap: 10px;
  align-items: center;
  width: 250px;
  box-sizing: border-box;
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: 12px;
  padding: 12px;
  color: var(--text);
  transition: border-color 0.15s, transform 0.15s;
}
.file-link:hover {
  border-color: var(--accent);
  transform: translateY(-2px);
  text-decoration: none;
}
.file-ico {
  font-size: 26px;
  line-height: 1;
}
.file-info {
  font-size: 13px;
  word-break: break-all;
  line-height: 1.5;
}
.att-del {
  position: absolute;
  top: -7px;
  right: -7px;
  width: 22px;
  height: 22px;
  border-radius: 50%;
  border: none;
  background: var(--danger);
  color: #fff;
  cursor: pointer;
  font-size: 13px;
  line-height: 1;
  padding: 0;
}
.dim {
  color: var(--text-dim);
}
.no-att {
  font-size: 13px;
  font-style: italic;
}
.lv-tag {
  display: inline-block;
  font-size: 11px;
  font-weight: 800;
  border-radius: 10px;
  padding: 1px 8px;
  white-space: nowrap;
}
.lv-tag.urgent {
  color: var(--danger);
  background: var(--hover);
  background: color-mix(in srgb, var(--danger) 12%, var(--panel-solid));
  border: 1px solid color-mix(in srgb, var(--danger) 35%, var(--line));
}
.lv-tag.important {
  color: var(--warn);
  background: var(--hover);
  background: color-mix(in srgb, var(--warn) 14%, var(--panel-solid));
  border: 1px solid color-mix(in srgb, var(--warn) 40%, var(--line));
}
@media (max-width: 640px) {
  .att-img,
  .att-img img {
    width: 104px;
  }
  .att-img img {
    height: 104px;
  }
  .file-link {
    width: 100%;
  }
}
</style>
