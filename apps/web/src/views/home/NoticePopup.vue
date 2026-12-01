<script setup>
// 新公告弹窗：一次性列出所有未读公告（多条不叠窗），紧急公告红描边+呼吸动画。
// 弹窗不自动消失——自动关掉等于用户没看见却已算「已读」；关闭（×/我知道了/点遮罩）都由父级 POST seen。
import { computed } from 'vue'
import AnnModal from './AnnModal.vue'
import { annAttUrl, annLevel, ANN_LEVELS, sortByLevel } from './notices'
import { rtLines } from '../../utils/richtext'

const props = defineProps({
  modelValue: { type: Boolean, default: false },
  list: { type: Array, default: () => [] },
})
const emit = defineEmits(['update:modelValue'])

const sorted = computed(() => sortByLevel(props.list))
const title = computed(() =>
  sorted.value.length > 1 ? `📢 ${sorted.value.length} 条新公告` : '📢 新公告',
)
const level = computed(() => (sorted.value.some((a) => annLevel(a) === 'urgent') ? 'urgent' : 'normal'))

function close() {
  emit('update:modelValue', false)
}

/** 正文是富文本，按行拆开渲染，避免露出 &lt;div&gt; 标签 */
function lines(a) {
  return rtLines(a.content || '')
}
</script>

<template>
  <AnnModal :model-value="modelValue" :title="title" :level="level" @update:model-value="close">
    <div v-for="a in sorted" :key="a.id" class="pop-item">
      <div class="row">
        <span v-if="annLevel(a) !== 'normal'" class="lv-tag" :class="annLevel(a)">{{ ANN_LEVELS[annLevel(a)].label }}</span>
        <span class="pop-time">{{ String(a.created_at || '').slice(0, 16) }}</span>
      </div>
      <div class="pop-title">{{ a.title }}</div>
      <div v-if="a.content" class="pop-content">
        <div v-for="(line, i) in lines(a)" :key="i" v-html="line.html"></div>
      </div>
      <div v-if="a.attachments && a.attachments.length" class="pop-atts">
        <a v-for="att in a.attachments" :key="att.id" :href="annAttUrl(a, att.id)" download>📎 {{ att.name }}</a>
      </div>
    </div>

    <template #footer>
      <span class="dim">关闭后不再提醒</span>
      <button class="btn primary" @click="close">我知道了</button>
    </template>
  </AnnModal>
</template>

<style scoped>
.pop-item {
  padding: 13px 0;
  border-bottom: 1px dashed var(--line);
}
.pop-item:first-child {
  padding-top: 2px;
}
.pop-item:last-child {
  border-bottom: none;
  padding-bottom: 2px;
}
.pop-title {
  font-size: 16px;
  font-weight: 800;
  margin: 7px 0 6px;
  line-height: 1.45;
}
.pop-time {
  font-size: 12px;
  color: var(--text-dim);
}
.pop-content {
  word-break: break-word;
  font-size: 14px;
  line-height: 1.75;
  color: var(--text);
}
.pop-atts {
  margin-top: 10px;
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}
.pop-atts a {
  font-size: 12.5px;
  border: 1px solid var(--line);
  border-radius: 9px;
  padding: 4px 10px;
  color: var(--accent-strong);
  word-break: break-all;
}
.dim {
  font-size: 12.5px;
  color: var(--text-dim);
}
.lv-tag {
  display: inline-block;
  font-size: 11px;
  font-weight: 800;
  border-radius: 10px;
  padding: 1px 8px;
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
@media (max-width: 640px) {
  .pop-title {
    font-size: 15px;
  }
}
</style>
