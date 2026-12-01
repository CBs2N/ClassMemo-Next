<script setup>
// 班级公告列表块：级别排序（由父级排好传入）、📎N 附件徽标、80 字截断；点卡 emit open 进详情模态。
import { annLevel, ANN_LEVELS } from './notices'
import { plainText } from '../../utils/richtext'

defineProps({
  list: { type: Array, default: () => [] },
  loading: { type: Boolean, default: false },
  failed: { type: Boolean, default: false },
})
const emit = defineEmits(['open'])

function trunc(text) {
  const s = plainText(text) // 富文本先转纯文本，否则列表里会露出 <div> 标签
  return s.length > 80 ? s.slice(0, 80) + '…' : s
}
function dateOnly(createdAt) {
  return String(createdAt || '').split(' ')[0] || ''
}
/** 元信息按「有值才拼」——避免作者为空时行首剩一个孤零零的分隔点 */
function metaOf(a) {
  const parts = []
  if (a.createdBy) parts.push(a.createdBy)
  const d = dateOnly(a.created_at)
  if (d) parts.push(d)
  if (a.expiresAt) parts.push(a.expiresAt + ' 后过期')
  return parts.join(' · ')
}
</script>

<template>
  <div class="notice-list">
    <div v-if="loading" class="notice-empty">加载中…</div>
    <div v-else-if="failed" class="notice-empty">公告加载失败</div>
    <div v-else-if="!list.length" class="notice-empty">暂无公告</div>
    <template v-else>
      <div
        v-for="a in list"
        :key="a.id"
        class="notice-card"
        :class="annLevel(a) === 'normal' ? '' : 'lv-' + annLevel(a)"
        style="cursor: pointer"
        title="点击查看详情"
        @click="emit('open', a.id)"
      >
        <div class="notice-title">
          <span v-if="annLevel(a) !== 'normal'" class="lv-tag" :class="annLevel(a)">{{ ANN_LEVELS[annLevel(a)].label }}</span>
          {{ a.title }}
          <span v-if="a.attachments && a.attachments.length" class="ann-att-badge">📎 {{ a.attachments.length }}</span>
          <span class="ann-open-hint">详情 ›</span>
        </div>
        <div v-if="a.content" class="notice-content">{{ trunc(a.content) }}</div>
        <div class="notice-meta">{{ metaOf(a) }}</div>
      </div>
    </template>
  </div>
</template>

<style scoped>
.notice-list {
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.notice-card {
  background: var(--panel);
  border: 1px solid var(--line);
  border-radius: var(--radius);
  padding: 14px 18px;
  box-shadow: var(--shadow);
  backdrop-filter: var(--blur);
  animation: fadeUp 0.3s ease both;
  transition: border-color 0.15s, transform 0.15s;
}
.notice-card:hover {
  border-color: var(--accent);
  transform: translateY(-2px);
}
.notice-title {
  font-weight: 800;
  font-size: 15.5px;
  line-height: 1.5;
  word-break: break-word;
}
.notice-content {
  font-size: 13.5px;
  line-height: 1.7;
  color: var(--text);
  margin-top: 6px;
  word-break: break-word;
}
.notice-meta {
  font-size: 12px;
  color: var(--text-dim);
  margin-top: 6px;
}
.ann-open-hint {
  float: right;
  font-size: 12px;
  color: var(--text-dim);
  font-weight: 400;
}
.ann-att-badge {
  display: inline-block;
  font-size: 11px;
  font-weight: 800;
  color: var(--accent-strong);
  background: var(--active-bg);
  border: 1px solid var(--line);
  border-radius: 12px;
  padding: 0 8px;
  margin-left: 8px;
  vertical-align: 1px;
}
/* 级别配色 */
.lv-tag {
  display: inline-block;
  font-size: 11px;
  font-weight: 800;
  border-radius: 10px;
  padding: 1px 8px;
  vertical-align: 1px;
  white-space: nowrap;
  margin-right: 6px;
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
.notice-card.lv-urgent {
  border-color: color-mix(in srgb, var(--danger) 40%, var(--line));
}
.notice-card.lv-urgent .notice-title {
  color: var(--danger);
}
.notice-card.lv-important {
  border-color: color-mix(in srgb, var(--warn) 45%, var(--line));
}
.notice-card.lv-important .notice-title {
  color: var(--warn);
}
.notice-empty {
  border: 1px dashed var(--line);
  border-radius: var(--radius);
  padding: 24px;
  text-align: center;
  color: var(--text-dim);
  font-size: 13.5px;
}
@keyframes fadeUp {
  from {
    opacity: 0;
    transform: translateY(8px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
</style>
