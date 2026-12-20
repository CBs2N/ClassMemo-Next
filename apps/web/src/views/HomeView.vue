<script setup>
// 班级门户主页：信息聚合，内容块的顺序/显隐由 GET /api/home-layout 驱动（接口失败用兜底顺序）。
// 节日横幅不进布局配置（当天的事实，不该被版式设置顺手藏掉），恒先显示。
import { computed, onBeforeMount, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { api } from '../api/client'
import { onWs, onWsReconnect } from '../ws'
import { useAuthStore } from '../stores/auth'
import { useUiStore } from '../stores/ui'
import {
  invalidateDoneCache,
  invalidateDutyCache,
  invalidateHomeCache,
  invalidateMemoCache,
  invalidateTodayCache,
  memoPeriod,
  todayLocal,
} from './home/homeData'
import { mergePopupNotices, sortByLevel } from './home/notices'
import GreetingStrip from './home/GreetingStrip.vue'
import CountdownStrip from './home/CountdownStrip.vue'
import ProgressStrip from './home/ProgressStrip.vue'
import WeatherBlock from './home/WeatherBlock.vue'
import BirthdayBlock from './home/BirthdayBlock.vue'
import HomeworkBlock from './home/HomeworkBlock.vue'
import DutyBlock from './home/DutyBlock.vue'
import NoticesBlock from './home/NoticesBlock.vue'
import NoticeDetailModal from './home/NoticeDetailModal.vue'
import NoticePopup from './home/NoticePopup.vue'
import ImageLightbox from './home/ImageLightbox.vue'

const auth = useAuthStore()
const ui = useUiStore()

/* 内置块标题。问候语/学期进度/倒计时不带标题：本身就是自解释的一行/一排。
   生日块的标题由组件内部渲染——当天没人过生日时连标题一起隐藏。 */
const BUILTIN_TITLES = {
  homework: '📝 今日作业',
  birthday: '',
  duty: '🧹 今日值日',
  notices: '📢 班级公告',
  weather: '🌤️ 天气',
  countdown: '',
  progress: '',
  greeting: '',
}
const BLOCK_COMPS = {
  greeting: GreetingStrip,
  countdown: CountdownStrip,
  progress: ProgressStrip,
  weather: WeatherBlock,
  birthday: BirthdayBlock,
  homework: HomeworkBlock,
  duty: DutyBlock,
}
// 「小条」板块：都只有一行内容，相邻时并成一行显示，信息密度高得多
const STRIP_KEYS = ['greeting', 'countdown', 'progress']
// /api/home-layout 挂掉时的兜底顺序：主页可以少东西，但不能空白
const FALLBACK_KEYS = ['greeting', 'countdown', 'progress', 'weather', 'birthday', 'homework', 'duty', 'notices']

/* ================= 节日横幅 ================= */
const festivalText = ref('')
async function loadFestival() {
  try {
    const r = await api.get('/api/greeting')
    festivalText.value = (r && r.text) || ''
  } catch {
    festivalText.value = '' // 忽略：横幅属于锦上添花
  }
}

/* ================= 布局 ================= */
const layout = ref({ canEdit: false, blocks: [] })
const layoutReady = ref(false)

async function loadLayout() {
  try {
    const r = await api.get('/api/home-layout')
    layout.value = { canEdit: !!r.canEdit, blocks: Array.isArray(r.blocks) ? r.blocks : [] }
  } catch {
    layout.value = {
      canEdit: false,
      blocks: FALLBACK_KEYS.map((key) => ({ id: 'fallback-' + key, type: 'builtin', key, hidden: false })),
    }
  }
  layoutReady.value = true
}

/** 认不出来的块当它不存在，别渲染半个空壳 */
function isKnownBlock(b) {
  if (!b) return false
  if (b.type === 'builtin') return Object.prototype.hasOwnProperty.call(BUILTIN_TITLES, String(b.key || ''))
  if (b.type === 'text') return !!b.title || String(b.text || '').trim() !== ''
  if (b.type === 'link') return !!(b.title || b.url)
  return false
}

/** 相邻的小条攒成一组（strip），遇到别的块就收尾；顺序仍由布局决定 */
const parts = computed(() => {
  const out = []
  const seenBuiltins = new Set()
  let strip = null
  for (const b of layout.value.blocks) {
    if (!b || b.hidden === true || !isKnownBlock(b)) continue
    if (b.type === 'builtin') {
      const key = String(b.key || '')
      if (seenBuiltins.has(key)) continue
      seenBuiltins.add(key)
    }
    const isStrip = b.type === 'builtin' && STRIP_KEYS.includes(String(b.key || ''))
    if (isStrip) {
      if (!strip) {
        strip = []
        out.push(strip)
      }
      strip.push(b)
    } else {
      strip = null
      out.push(b)
    }
  }
  return out
})

function partKey(part) {
  if (Array.isArray(part)) return 'strip:' + part.map((b) => String(b.id ?? b.key)).join(',')
  return part.type + ':' + String(part.id ?? part.key ?? part.title ?? part.url ?? '')
}

/** link 块只认 http(s)：老数据或别处写进来的 javascript: 之类，绝不能变成可点的链接 */
function linkSafe(b) {
  return /^https?:\/\//i.test(String(b.url || ''))
}

/* ================= 公告（列表状态归主页管：弹窗与块的显隐无关） ================= */
const notices = ref([])
const noticesLoaded = ref(false)
const noticesFailed = ref(false)
let noticeRequest = 0

async function loadNotices() {
  const request = ++noticeRequest
  try {
    const r = await api.get('/api/announcements')
    if (request !== noticeRequest) return
    notices.value = sortByLevel(((r && r.announcements) || []).filter((a) => a.active))
    noticesLoaded.value = true
    noticesFailed.value = false
    popNewNotices() // 没读过的才弹，弹过就标记已读
  } catch {
    if (request !== noticeRequest) return
    noticesFailed.value = true
    noticesLoaded.value = false
  }
}

/* ---- 新公告弹窗：一条公告对一个人只弹一次；每次刷新都弹很快就变成噪音 ---- */
const poppedIds = new Set() // 本次会话已经弹过的（标记已读的请求失败也不会重复弹）
const popList = ref([])

function popNewNotices() {
  // 弹窗打开期间公告可能继续上传附件或被删除；用最新列表同步已弹项。
  popList.value = mergePopupNotices(popList.value, notices.value, poppedIds)
}

function closePopup() {
  const ids = popList.value.map((a) => a.id)
  popList.value = []
  if (!ids.length) return
  // 关掉就算看过了；标记失败不打扰用户：大不了下次再弹一次
  api
    .post('/api/announcements/seen', { ids })
    .then(() => {
      ids.forEach((id) => {
        const a = notices.value.find((x) => x.id === id)
        if (a) a.seen = true
      })
    })
    .catch(() => {})
}

/* ---- 公告详情模态 ---- */
const detailId = ref(null)
const detailAnn = computed(() => (detailId.value == null ? null : notices.value.find((a) => a.id === detailId.value) || null))
// 重新拉取后该公告已不存在（比如被删了）：自动收起详情
watch(detailAnn, (v) => {
  if (detailId.value != null && !v) detailId.value = null
})

async function deleteAttachment(att) {
  const a = detailAnn.value
  if (!a) return
  if (!(await ui.confirm(`确定删除附件「${att.name}」吗？`, true))) return
  try {
    await api.del(`/api/announcements/${a.id}/attachments/${encodeURIComponent(att.id)}`)
    ui.toast('附件已删除', 'ok')
    await loadNotices()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}

/* ---- 图片灯箱 ---- */
const lightbox = ref(null) // {src, name}

/* ---- Esc：先关最上层（灯箱 → 新公告弹窗 → 详情模态） ---- */
function onKeydown(e) {
  if (e.key !== 'Escape') return
  if (lightbox.value) lightbox.value = null
  else if (popList.value.length) closePopup()
  else if (detailId.value != null) detailId.value = null
}

function closeLightbox(visible) {
  if (!visible) lightbox.value = null
}

/* ================= 生命周期与实时消息 ================= */
let offAnn = null
let offLayout = null
let offMemoUpdate = null
let offLong = null
let offDuty = null
let offOverride = null
let offHolidays = null
let clockTimer = null
let offDone = null
let offReconnect = null

// 只重建受事件影响的数据块，天气、生日、倒计时等不相关的组件保持挂载。
const refreshKeys = ref({ greeting: 0, countdown: 0, progress: 0, weather: 0, birthday: 0, homework: 0, duty: 0 })
function refreshDataBlocks(...keys) {
  const targets = keys.length ? keys : Object.keys(refreshKeys.value)
  for (const key of targets) refreshKeys.value[key]++
}
function refreshHomework() {
  invalidateMemoCache()
  refreshDataBlocks('homework', 'progress')
}
function refreshDuty() {
  invalidateDutyCache()
  refreshDataBlocks('duty')
}

// 每次进首页都丢掉上一轮缓存：homeData 的缓存是模块级的，
// 离开首页再回来时如果不失效，拿到的还是上一次的作业 —— 必须手动刷新才对。
// onBeforeMount 要早于子组件的 onMounted（子组件是在 mounted 里才来取数据的）。
onBeforeMount(() => {
  invalidateHomeCache()
})

// 页面一直开着跨天：可见时发现本地日期变了，同样要让缓存与数据块失效
let lastLocalDay = todayLocal()
let lastPeriod = memoPeriod()
function refreshEffectiveDate() {
  invalidateTodayCache()
  refreshDataBlocks('homework', 'progress')
}
function onVisible() {
  if (document.visibilityState !== 'visible') return
  const day = todayLocal()
  const period = memoPeriod()
  if (day === lastLocalDay && period === lastPeriod) return
  lastPeriod = period
  if (day === lastLocalDay) {
    refreshEffectiveDate()
    return
  }
  lastLocalDay = day
  invalidateHomeCache()
  refreshDataBlocks()
  loadFestival()
  loadNotices()
}

onMounted(() => {
  loadFestival()
  // 公告先拉：它不依赖布局能不能加载成功，布局接口出问题时公告和新公告提醒照样要能用
  loadNotices()
  loadLayout()
  offAnn = onWs('announcement', loadNotices) // 重拉公告 + 弹未读
  offLayout = onWs('home-layout', loadLayout)
  offMemoUpdate = onWs('memo-update', refreshHomework)
  offLong = onWs('longhw', refreshHomework)
  offDuty = onWs('duty', refreshDuty)
  offHolidays = onWs('holidays', () => {
    refreshDuty()
    loadFestival()
  })
  offOverride = onWs('memo-override', refreshEffectiveDate)
  // 前台一直开着也能跨过午夜和早上八点。普通检查只读时钟，不访问网络。
  clockTimer = setInterval(onVisible, 15000)
  // 同一账号在别的设备上勾了作业 → 这台设备的"今日作业"也要立刻变绿
  offDone = onWs('homework-done', () => {
    invalidateDoneCache()
    refreshDataBlocks('homework')
  })
  // 断线重连后补拉：断线期间错过的广播不会重放
  offReconnect = onWsReconnect(() => {
    invalidateHomeCache()
    refreshDataBlocks()
    loadFestival()
    loadNotices()
    loadLayout()
  })
  document.addEventListener('keydown', onKeydown)
  document.addEventListener('visibilitychange', onVisible)
})
onBeforeUnmount(() => {
  if (offAnn) offAnn()
  if (offLayout) offLayout()
  if (offMemoUpdate) offMemoUpdate()
  if (offLong) offLong()
  clearInterval(clockTimer)
  if (offOverride) offOverride()
  if (offHolidays) offHolidays()
  if (offDuty) offDuty()
  if (offDone) offDone()
  if (offReconnect) offReconnect()
  document.removeEventListener('keydown', onKeydown)
  document.removeEventListener('visibilitychange', onVisible)
})
</script>

<template>
  <div class="home">
    <div v-if="festivalText" class="festival-banner">🎉 {{ festivalText }}</div>

    <div class="home-blocks">
      <template v-for="part in parts" :key="partKey(part)">
        <!-- 相邻小条并成一行 -->
        <div v-if="Array.isArray(part)" class="hb-strip">
          <component
            v-for="b in part"
            :is="BLOCK_COMPS[b.key]"
            :key="refreshKeys[b.key] + ':' + String(b.id ?? b.key)"
          />
        </div>

        <!-- 内置块 -->
        <section
          v-else-if="part.type === 'builtin'"
          class="hb"
          :class="{ 'hb-center': part.key === 'greeting' || part.key === 'progress' }"
        >
          <div v-if="BUILTIN_TITLES[part.key]" class="hb-title">{{ BUILTIN_TITLES[part.key] }}</div>
          <NoticesBlock
            v-if="part.key === 'notices'"
            :list="notices"
            :loading="!noticesLoaded && !noticesFailed"
            :failed="noticesFailed"
            @open="detailId = $event"
          />
          <component v-else :is="BLOCK_COMPS[part.key]" :key="refreshKeys[part.key] + ':' + part.key" />
        </section>

        <!-- 自定义文字块 -->
        <section v-else-if="part.type === 'text'" class="hb">
          <div v-if="part.title" class="hb-title">{{ part.title }}</div>
          <div class="card hb-text">{{ part.text }}</div>
        </section>

        <!-- 自定义链接块 -->
        <section v-else class="hb">
          <a v-if="linkSafe(part)" class="card hb-link" :href="part.url" target="_blank" rel="noopener noreferrer">
            <span class="hb-link-ico">🔗</span>
            <span class="hb-link-main">
              <span class="hb-link-name">{{ part.title || part.url || '链接' }}</span>
              <div v-if="part.desc" class="hb-link-desc">{{ part.desc }}</div>
            </span>
            <span class="hb-link-go">打开 ↗</span>
          </a>
          <div v-else class="card hb-link is-bad">
            <span class="hb-link-ico">🔗</span>
            <span class="hb-link-main">
              <span class="hb-link-name">{{ part.title || part.url || '链接' }}</span>
              <div v-if="part.desc" class="hb-link-desc">{{ part.desc }}</div>
            </span>
            <span class="hb-link-go">链接无效</span>
          </div>
        </section>
      </template>

      <!-- 一块都没有（全被隐藏）时给个说法，否则看着就像页面坏了 -->
      <div v-if="layoutReady && !parts.length" class="notice-empty">
        主页的内容块都被隐藏了{{ layout.canEdit ? '，可在后台「主页布局」里打开' : '' }}
      </div>
    </div>

    <NoticeDetailModal
      :model-value="detailId != null"
      :announcement="detailAnn"
      :admin="auth.isSuper"
      @update:model-value="(v) => (detailId = v ? detailId : null)"
      @delete-att="deleteAttachment"
      @show-image="lightbox = $event"
    />
    <NoticePopup :model-value="popList.length > 0" :list="popList" @update:model-value="closePopup" />
    <ImageLightbox
      :model-value="!!lightbox"
      :src="lightbox ? lightbox.src : ''"
      :name="lightbox ? lightbox.name : ''"
      @update:model-value="closeLightbox"
    />
  </div>
</template>

<style scoped>
.home {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

/* ---- 节日祝福横幅 ---- */
.festival-banner {
  margin: 0 auto;
  max-width: 560px;
  text-align: center;
  padding: 13px 26px;
  border-radius: 32px;
  font-size: 20px;
  font-weight: 900;
  letter-spacing: 3px;
  color: var(--danger);
  background: var(--hover);
  background: linear-gradient(
    120deg,
    color-mix(in srgb, var(--danger) 12%, transparent),
    color-mix(in srgb, var(--warn) 16%, transparent)
  );
  border: 1px solid color-mix(in srgb, var(--warn) 45%, var(--line));
  box-shadow: var(--shadow);
  animation: fadeUp 0.5s ease both;
}

/* ---- 内容块 ---- */
.home-blocks {
  display: flex;
  flex-direction: column;
  gap: 14px;
}
.hb {
  animation: fadeUp 0.35s ease both;
}
.hb-center {
  text-align: center;
}
.hb-strip {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px 10px;
}
.hb-strip > * {
  display: flex;
  align-items: center;
}
.hb-title {
  font-size: 17px;
  font-weight: 800;
  margin: 0 0 10px;
  border-left: 4px solid var(--accent);
  padding-left: 10px;
}
.hb-text {
  white-space: pre-wrap;
  word-break: break-word;
  font-size: 14.5px;
  line-height: 1.75;
}
.hb-link {
  display: flex;
  align-items: center;
  gap: 12px;
  color: var(--text);
  transition: transform 0.15s, border-color 0.15s, box-shadow 0.15s;
}
a.hb-link:hover {
  transform: translateY(-2px);
  border-color: var(--accent);
  box-shadow: var(--shadow-lg);
  text-decoration: none;
}
.hb-link-ico {
  font-size: 24px;
  line-height: 1;
  flex-shrink: 0;
}
.hb-link-main {
  min-width: 0;
}
.hb-link-name {
  font-size: 15px;
  font-weight: 800;
  word-break: break-all;
}
.hb-link-desc {
  font-size: 12.5px;
  color: var(--text-dim);
  margin-top: 2px;
  word-break: break-word;
}
.hb-link-go {
  margin-left: auto;
  font-size: 12px;
  color: var(--accent-strong);
  flex-shrink: 0;
}
.hb-link.is-bad .hb-link-go {
  color: var(--danger);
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
    transform: translateY(10px);
  }
  to {
    opacity: 1;
    transform: none;
  }
}
@media (max-width: 880px) {
  .festival-banner {
    font-size: 17px;
    padding: 11px 18px;
  }
  .hb-title {
    font-size: 16px;
    margin-bottom: 8px;
  }
}
</style>
