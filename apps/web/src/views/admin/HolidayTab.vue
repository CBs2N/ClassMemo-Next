<script setup>
// 假期 / 调休：一行一条的纯文本列表 + 一键同步法定节假日 + 导入寒暑假预设。
// 对应 legacy 的 HolidayTab。
import { ref, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

// 星期几：数字 → 中文（列表里 #work 后面要显示「周三」）
const WEEK_CN = { 1: '一', 2: '二', 3: '三', 4: '四', 5: '五' }
// 「一」…「五」/「1」…「5」→ 数字
const WEEK_NUM = { 一: 1, 二: 2, 三: 3, 四: 4, 五: 5 }

const text = ref('')
const holidaysLoaded = ref(false)
const msg = ref('')
const toolMsg = ref('')
const saving = ref(false)

const thisYear = new Date().getFullYear()
const years = [thisYear - 1, thisYear, thisYear + 1]
const syncYear = ref(thisYear)

const presets = ref([])
const presetYear = ref('')

/** 服务端存的假期 → 文本框里的一行一条 */
async function loadHolidays() {
  try {
    const r = await api.get('/api/holidays')
    text.value = (r.holidays || [])
      .map((h) => {
        const base = `${h.date} ${h.name}`
        if (h.type !== 'work') return base
        return `${base} #work${h.weekday ? '周' + WEEK_CN[h.weekday] : ''}`
      })
      .join('\n')
    holidaysLoaded.value = true
  } catch (e) {
    holidaysLoaded.value = false
    msg.value = '假期列表读取失败：' + e.message
  }
}

/** 可导入的寒暑假预设（上海校历） */
async function loadPresets() {
  try {
    const r = await api.get('/api/holidays/presets')
    presets.value = r.presets || []
    presetYear.value = presets.value[0] || ''
  } catch {
    presets.value = []
  }
}
onMounted(() => {
  loadHolidays()
  loadPresets()
})

/** 文本 → [{date, name, type, weekday}]；格式不对就返回 error */
function parse() {
  const lines = text.value.split('\n').map((l) => l.trim()).filter(Boolean)
  const list = []
  for (const line of lines) {
    const m = line.match(/^(\d{4}-\d{2}-\d{2})\s+(.+)$/)
    if (!m) return { error: `格式错误：${line}（应为「2026-10-01 国庆节」）` }
    let name = m[2].trim()
    let type = 'off'
    let weekday = null
    // 调休标记：名称后面挂 #work周三 / #work 3
    const wm = name.match(/#work\s*周?\s*([一二三四五1-5])?\s*$/)
    if (wm) {
      type = 'work'
      weekday = wm[1] ? WEEK_NUM[wm[1]] ?? parseInt(wm[1], 10) : null
      name = name.slice(0, wm.index).trim()
    }
    list.push({ date: m[1], name: name || (type === 'work' ? '调休上课' : '假期'), type, weekday })
  }
  return { holidays: list }
}

async function save() {
  if (!holidaysLoaded.value) {
    msg.value = '假期列表尚未读取成功，请重新进入后再保存'
    return
  }
  msg.value = ''
  const parsed = parse()
  if (parsed.error) {
    msg.value = parsed.error
    return
  }
  saving.value = true
  try {
    await api.put('/api/holidays', { holidays: parsed.holidays })
    msg.value = `✓ 已保存 ${parsed.holidays.length} 条，课表即时生效`
    ui.toast('假期设置已保存')
    bumpSaved()
  } catch (e) {
    msg.value = e.message
  } finally {
    saving.value = false
  }
}

/** 同步国务院安排的法定节假日与调休 */
async function sync() {
  toolMsg.value = '同步中，请稍候…'
  try {
    const r = await api.post('/api/holidays/sync', { year: Number(syncYear.value) })
    toolMsg.value = `✓ 已同步 ${syncYear.value} 年法定节假日与调休 ${r.synced} 条（当前共 ${r.total} 条），课表即时生效`
    await loadHolidays()
    bumpSaved()
  } catch (e) {
    toolMsg.value = e.message
  }
}

/** 导入寒暑假预设（导入后可在上面手改） */
async function importPreset() {
  toolMsg.value = '导入中…'
  try {
    const r = await api.post('/api/holidays/preset', { year: presetYear.value })
    toolMsg.value = `✓ 已导入「${presetYear.value}」寒暑假共 ${r.added} 天（当前共 ${r.total} 条），可在上方列表微调`
    await loadHolidays()
    bumpSaved()
  } catch (e) {
    toolMsg.value = e.message
  }
}
</script>

<template>
  <div>
    <div class="section-title">假期</div>

    <div class="card">
      <div class="tip">
        格式 <code>日期 名称</code>，每行一条。<br />
        <b>放假</b>：课表显示「今天放假」，值日不排。<br />
        <b>调休</b>：名称后加 <code>#work周三</code> 指定补哪天的课，如
        <code>2026-10-11 调休上课 #work周三</code>；不写星期则按当天日历星期。
        漏写时课表会提示，不会静默按错。
      </div>
      <div class="field">
        <label>假期列表（每行一条）</label>
        <textarea
          v-model="text"
          class="textarea"
          rows="10"
          placeholder="2026-10-01 国庆节
2026-10-11 调休上课 #work周三
2026-10-12 调休上课 #work周四"
        ></textarea>
      </div>
      <button class="btn primary wide" :disabled="saving || !holidaysLoaded" @click="save">保存</button>
      <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
    </div>

    <div class="card tools">
      <b class="tools-title">⚡ 自动同步</b>
      <div class="tip">
        法定节假日与调休来自国务院安排，可一键同步；寒暑假为上海校历预设，可导入微调。按日期覆盖，其他日期不受影响。
      </div>
      <div class="row tool-row">
        <div class="field grow">
          <label>同步法定节假日（年份）</label>
          <select v-model="syncYear" class="select">
            <option v-for="y in years" :key="y" :value="y">{{ y }} 年</option>
          </select>
        </div>
        <button class="btn primary" @click="sync">🔄 同步法定节假日</button>
        <div class="field grow">
          <label>导入寒暑假（上海校历预设）</label>
          <select v-model="presetYear" class="select">
            <option v-if="!presets.length" value="">（不可用）</option>
            <option v-for="p in presets" :key="p" :value="p">{{ p }}</option>
          </select>
        </div>
        <button class="btn primary" :disabled="!presetYear" @click="importPreset">📥 导入预设</button>
      </div>
      <div v-if="toolMsg" class="msg" :class="{ ok: toolMsg.startsWith('✓') }">{{ toolMsg }}</div>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
}

.card {
  margin-bottom: 16px;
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

.tip code {
  background: var(--active-bg);
  padding: 1px 6px;
  border-radius: 6px;
}

.tools-title {
  font-size: 15px;
}

.tool-row {
  align-items: flex-end;
}

.grow {
  flex: 1;
  min-width: 150px;
  margin: 0;
}

.btn.wide {
  width: 100%;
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
