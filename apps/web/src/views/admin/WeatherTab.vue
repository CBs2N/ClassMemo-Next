<script setup>
// 天气设置：开关 + 城市名。服务端统一取数并缓存 10 分钟。
// 对应 legacy 的 WeatherTab。
import { ref, computed, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useUiStore } from '../../stores/ui'

const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

const settings = ref(null) // 服务端原样返回的 {city, lat, lon, enabled}
const loaded = ref(false)
const city = ref('')
const enabled = ref(true)
const msg = ref('')
const saving = ref(false)

async function load() {
  try {
    const r = await api.get('/api/weather/settings')
    const s = (r && r.settings) || {}
    settings.value = s
    enabled.value = s.enabled !== false
    city.value = s.city || ''
    loaded.value = true
  } catch (e) {
    loaded.value = false
    msg.value = '天气设置读取失败：' + e.message
  }
}
onMounted(load)

/** 当前生效状态的摘要（读到的坐标可能还没查出来，这时不显示） */
const nowText = computed(() => {
  const s = settings.value
  const name = (s && s.city) || city.value || '—'
  const lat = Number(s && s.lat)
  const lon = Number(s && s.lon)
  const coord =
    Number.isFinite(lat) && Number.isFinite(lon)
      ? `（${lat.toFixed(2)}, ${lon.toFixed(2)}）`
      : ''
  const on = s && s.enabled === false ? '已关闭' : '已开启'
  return `当前：${name}${coord} · ${on}`
})

async function save() {
  if (!loaded.value) {
    msg.value = '天气设置尚未读取成功，请重新进入后再保存'
    return
  }
  msg.value = ''
  const name = city.value.trim()
  if (!name) {
    msg.value = '城市名不能为空'
    return
  }
  saving.value = true
  try {
    const r = await api.put('/api/weather/settings', { city: name, enabled: enabled.value })
    const s = (r && r.settings) || {}
    settings.value = s
    city.value = s.city || name
    msg.value = '✓ 已保存，主页天气立即生效'
    ui.toast('天气设置已保存')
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
    <div class="section-title">天气</div>
    <div class="card form">
      <div class="tip">
        数据来自 <b>Open-Meteo</b>，服务器统一取数并缓存 10 分钟。城市填中文名，保存时自动查坐标。
      </div>
      <label class="switch">
        <input v-model="enabled" type="checkbox" />
        <span>启用天气</span>
      </label>
      <div class="field">
        <label>城市</label>
        <input v-model="city" class="input" maxlength="20" placeholder="如：上海" />
      </div>
      <div class="now">{{ nowText }}</div>
      <button class="btn primary wide" :disabled="saving || !loaded" @click="save">保存天气设置</button>
      <div v-if="msg" class="msg" :class="{ ok: msg.startsWith('✓') }">{{ msg }}</div>
      <div class="tip foot">
        关闭后主页隐藏天气块；只想隐藏主页块、保留详情页，请去「布局」关闭天气块。
      </div>
    </div>
  </div>
</template>

<style scoped>
.section-title {
  font-size: 15px;
  font-weight: 800;
  margin-bottom: 12px;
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

.foot {
  margin: 14px 0 0;
}

.switch {
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: 15px;
  font-weight: 700;
  cursor: pointer;
  margin-bottom: 12px;
}

.switch input {
  width: 18px;
  height: 18px;
}

.now {
  font-size: 12.5px;
  margin: -4px 0 6px;
}

.btn.wide {
  width: 100%;
  margin-top: 10px;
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
