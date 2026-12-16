<script setup>
// 桌面端设置页：托盘「设置」才回到这里，启动默认直接进班级平台。
// 悬浮窗不再是可执行文件，而是同一个 Tauri 进程的第二个 WebView 窗口。
import { computed, onBeforeUnmount, onMounted, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

const state = ref(null)
const busy = ref(false)
const message = ref('')
const serverInput = ref('')
const savingServer = ref(false)
const clientUpdate = ref(null)
let timer = null
let unlistenUpdate = null

const webVersion = computed(() => state.value?.webVersion || '未检测到')
const hasUpdate = computed(() => !!state.value?.hasUpdate)
const serverConfigured = computed(() => !!state.value?.serverBase)

async function refresh() {
  if (document.visibilityState === 'hidden') return
  try {
    const next = await invoke('get_state')
    if (!state.value && !serverInput.value) serverInput.value = next.serverBase || ''
    state.value = next
    if ('clientUpdate' in next) clientUpdate.value = next.clientUpdate
  } catch (e) {
    message.value = '读取状态失败：' + String(e)
  }
}

async function checkUpdate() {
  busy.value = true
  try {
    const r = await invoke('check_web_update')
    const version = r.version ? ` ${r.version}` : ''
    message.value = r.hasUpdate
      ? `检测到网页端更新${version}`
      : `未发现网页端更新${version}`
    await refresh()
  } catch (e) {
    message.value = '检查失败：' + String(e)
  } finally {
    busy.value = false
  }
}

async function checkClientUpdate(force = false) {
  busy.value = true
  try {
    const r = await invoke('check_client_update', { force })
    clientUpdate.value = r
    message.value = !r.hasUpdate
      ? `客户端已是最新版 ${r.latest}`
      : r.downloaded
        ? `客户端 ${r.latest} 已下载，点「立即安装」完成更新`
          : `发现客户端新版 ${r.latest}，安装包暂未就绪，请稍后再检查`
  } catch (e) {
    message.value = '检查客户端更新失败：' + String(e)
  } finally {
    busy.value = false
  }
}

async function installClientUpdate() {
  try {
    await invoke('install_client_update', { path: clientUpdate.value?.path || '' })
    message.value = '安装程序已启动，按提示完成即可'
  } catch (e) {
    message.value = '启动安装失败：' + String(e)
  }
}

async function run(cmd, args = {}) {
  try {
    message.value = (await invoke(cmd, args)) || '操作完成'
  } catch (e) {
    message.value = '操作失败：' + String(e)
  }
  await refresh()
}

async function setFlag(cmd, value) { await run(cmd, { enabled: value }) }

// w/h<=0 时后端只保存模式、跳过 set_size（C-CMD@1）
async function setMode(e) { await run('float_set_mode', { mode: e.target.value, w: 0, h: 0 }) }
async function setSimulate(e) { await run('float_set_simulate', { day: Number(e.target.value) }) }
async function setOpacity(e) { await run('float_set_opacity', { value: Number(e.target.value) }) }

async function saveServer() {
  savingServer.value = true
  try {
    await invoke('set_server_base', { base: serverInput.value.trim() })
    message.value = '地址已保存，平台已重新连接'
    await refresh()
  } catch (e) {
    message.value = '保存失败：' + String(e)
  } finally {
    savingServer.value = false
  }
}

onMounted(() => {
  invoke('launcher_shown').catch(() => {})
  refresh()
  listen('client-update-ready', (event) => {
    clientUpdate.value = event.payload
    message.value = `客户端 ${event.payload.latest} 已自动下载，点「立即安装」完成更新`
  }).then((fn) => { unlistenUpdate = fn }).catch(() => {})
  timer = setInterval(() => {
    if (document.visibilityState === 'visible') refresh()
  }, 15000)
})
onBeforeUnmount(() => {
  clearInterval(timer)
  if (unlistenUpdate) unlistenUpdate()
})
</script>

<template>
  <main class="shell">
    <header class="top">
      <div>
        <h1>班级平台 · 设置</h1>
        <p class="sub">Tauri 2 + Vue + Rust · 客户端 v{{ state?.clientVersion || '…' }}</p>
      </div>
      <span class="badge" :class="{ warn: hasUpdate }">
        {{ !serverConfigured ? '待配置服务器' : !state?.lastCheck ? '网页端尚未检查' : hasUpdate ? '网页端有更新' : '网页端已是最新' }}
      </span>
    </header>

    <p v-if="!serverConfigured" class="msg">首次使用请先在下方填写并保存服务器地址；保存前不会连接平台或检查更新。</p>

    <section class="card version">
      <div class="row">
        <div>
          <div class="label">网页端版本</div>
          <div class="big">{{ webVersion }}</div>
        </div>
        <div class="right">
          <div class="label">上次检查</div>
          <div class="small">{{ state?.lastCheck || '尚未检查' }}</div>
        </div>
      </div>
      <div class="small" style="margin-top:10px">
        客户端程序：{{ state?.clientVersion || '…' }}
        <template v-if="clientUpdate?.hasUpdate">
          · 有新版 {{ clientUpdate.latest }}
        </template>
      </div>
      <div class="actions">
        <button class="btn ghost" :disabled="busy || !serverConfigured" @click="checkUpdate">
          {{ busy ? '检查中…' : '↻ 检查更新' }}
        </button>
        <button class="btn ghost" :disabled="busy || !serverConfigured" @click="checkClientUpdate(false)">
          检查客户端更新
        </button>
        <button v-if="clientUpdate?.downloaded" class="btn primary" @click="installClientUpdate">
          立即安装 {{ clientUpdate.latest }}
        </button>
        <button class="btn" :disabled="!serverConfigured" @click="run('open_ui')">打开班级平台</button>
      </div>
    </section>

    <section class="card">
      <div class="label">课表悬浮窗</div>
      <div class="row">
        <div class="small">
          状态：{{ state?.floatVisible ? '正在显示' : '已隐藏' }}
          <span v-if="state">· {{ state.floatTopmost ? '置顶' : '普通窗口' }} · {{ state.floatMode }}</span>
        </div>
        <div class="actions">
          <button class="btn ghost" @click="run('float_show')">显示</button>
          <button class="btn ghost" @click="run('float_hide')">隐藏</button>
        </div>
      </div>
      <label class="switch">
        <input type="checkbox" :checked="state?.floatTopmost" @change="setFlag('float_set_topmost', $event.target.checked)" />
        <span>默认置顶</span>
      </label>
      <div class="opt">
        <span>默认模式</span>
        <select class="field select" :value="state?.floatMode || 'detailed'" @change="setMode">
          <option value="detailed">详细</option>
          <option value="compact">精简</option>
          <option value="minimal">极简</option>
        </select>
      </div>
      <div class="opt">
        <span>模拟课表</span>
        <select class="field select" :value="state?.floatSimulateDay ?? 0" @change="setSimulate">
          <option :value="0">跟随今天</option>
          <option :value="1">周一</option>
          <option :value="2">周二</option>
          <option :value="3">周三</option>
          <option :value="4">周四</option>
          <option :value="5">周五</option>
        </select>
      </div>
      <div class="opt">
        <span>不透明度（{{ Math.round((state?.floatOpacity ?? 1) * 100) }}%）</span>
        <input
          type="range"
          class="range"
          min="0.7"
          max="1"
          step="0.05"
          :value="state?.floatOpacity ?? 1"
          @change="setOpacity"
        />
      </div>
      <label class="switch">
        <input type="checkbox" :checked="state?.hideInFullscreen" @change="setFlag('float_set_hide_in_fullscreen', $event.target.checked)" />
        <span>全屏时隐藏任务栏条目（浮窗保持显示）</span>
      </label>
      <label class="switch">
        <input type="checkbox" :checked="state?.floatFocusMode ?? true" @change="setFlag('float_set_focus_mode', $event.target.checked)" />
        <span>上课专注模式（上课时切至极简并置顶）</span>
      </label>
      <div class="hint">悬浮窗是本程序的第二个页面，共用登录状态，不额外启动程序。以上修改保存后，悬浮窗会在 3 秒内自动生效。</div>
    </section>

    <section class="card">
      <div class="label">启动偏好</div>
      <label class="switch">
        <input type="checkbox" :checked="state?.autoCheck" @change="setFlag('set_auto_check', $event.target.checked)" />
        <span>打开时自动检查网页端更新</span>
      </label>
      <label class="switch">
        <input type="checkbox" :checked="state?.autoFloat" @change="setFlag('set_auto_float', $event.target.checked)" />
        <span>启动时自动显示课表悬浮窗</span>
      </label>
      <label class="switch">
        <input type="checkbox" :checked="state?.autoStart" @change="setFlag('float_set_auto_start', $event.target.checked)" />
        <span>开机自动启动（登录 Windows 后运行）</span>
      </label>
    </section>

    <section class="card">
      <div class="label">服务器地址</div>
      <div class="row">
        <input v-model="serverInput" class="field" placeholder="https://school.example.com" />
        <button class="btn ghost" :disabled="savingServer" @click="saveServer">保存并重连</button>
      </div>
      <div class="hint">首次使用必须填写学校提供的 https 地址；没有内置默认服务器。也可以用环境变量 CLASSMEMO_SERVER 显式覆盖。</div>
    </section>

    <p v-if="message" class="msg">{{ message }}</p>
  </main>
</template>
