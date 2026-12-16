<script setup>
// 登录页（唯一不带侧边栏的页面）= 旧版 login.html：
// 普通登录 + 首次登录设置（选职位 / 第二职位 / 新密码，POST /api/complete-setup）。
import { ref, computed, onMounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { api } from '../api/client'
import { safeRedirect } from '../router'
import { useAuthStore } from '../stores/auth'
import { useUiStore } from '../stores/ui'

const route = useRoute()
const router = useRouter()
const auth = useAuthStore()
const ui = useUiStore()

// 班级标题由后台配置，未登录也能读（/api/meta 公开）
async function loadClassTitle() {
  try {
    const meta = await api.get('/api/meta')
    ui.classTitle = (meta?.classTitle || '').trim()
  } catch { /* 取不到就用默认文案 */ }
}

// 'login' 登录表单；'setup' 首次登录设置
const mode = ref('login')
const busy = ref(false)
const error = ref('')

// 登录表单
const username = ref('')
const password = ref('')

// 首设表单
const positions = ref([])
const position = ref('')
const position2 = ref('')
const newPassword = ref('')
const confirmPassword = ref('')

const NONE_POS = '我不是以上职位'
const showPosition2 = computed(() => position.value && position.value !== NONE_POS)
const position2Options = computed(() => positions.value.filter((p) => p.position !== position.value))

async function submit() {
  if (!username.value || !password.value) {
    error.value = '请输入账号和密码'
    return
  }
  busy.value = true
  error.value = ''
  try {
    await auth.login(username.value.trim(), password.value)
    if (!auth.isLogin) throw new Error('登录失败，请重试')
    if (auth.user.firstLogin) {
      await enterSetup()
    } else {
      router.replace(safeRedirect(route.query.redirect))
    }
  } catch (e) {
    error.value = e.message || '登录失败'
  } finally {
    busy.value = false
  }
}

/** 进入首设：拉职位列表（非首登账号后端会返回空数组） */
async function enterSetup() {
  error.value = ''
  mode.value = 'setup'
  try {
    const data = await api.get('/api/positions')
    positions.value = data.positions || []
    const first = positions.value.find((p) => p.available)
    position.value = first ? first.position : ''
  } catch (e) {
    error.value = e.message
  }
}

async function submitSetup() {
  error.value = ''
  if (!position.value) return (error.value = '请选择职位')
  if (newPassword.value.length < 6) return (error.value = '新密码至少 6 位')
  if (newPassword.value.length > 72) return (error.value = '密码过长')
  if (newPassword.value !== confirmPassword.value) return (error.value = '两次输入的密码不一致')
  busy.value = true
  try {
    const data = await api.post('/api/complete-setup', {
      position: position.value,
      position2: showPosition2.value ? position2.value || undefined : undefined,
      newPassword: newPassword.value,
    })
    auth.setUser(data.user)
    router.replace(safeRedirect(route.query.redirect))
  } catch (e) {
    error.value = e.message
  } finally {
    busy.value = false
  }
}

onMounted(async () => {
  void loadClassTitle()
  if (!auth.ready) await auth.fetchMe()
  if (auth.isLogin) {
    if (auth.user.firstLogin) enterSetup()
    else router.replace(safeRedirect(route.query.redirect))
  }
})
</script>

<template>
  <div class="login-wrap">
    <!-- 登录 -->
    <form v-if="mode === 'login'" class="login-card" @submit.prevent="submit">
      <div class="mark">📒</div>
      <h1>{{ ui.classTitle || '我的班级' }} · 班级门户</h1>
      <p class="sub">登录后使用全部功能</p>

      <label>
        <span>账号</span>
        <input v-model="username" placeholder="姓名拼音首字母+学号" autocomplete="username" :disabled="busy" />
      </label>
      <label>
        <span>密码</span>
        <input v-model="password" type="password" autocomplete="current-password" :disabled="busy" />
      </label>

      <p v-if="error" class="err">{{ error }}</p>

      <button class="go" type="submit" :disabled="busy">{{ busy ? '登录中…' : '登 录' }}</button>
    </form>

    <!-- 首次登录设置 -->
    <form v-else class="login-card" @submit.prevent="submitSetup">
      <div class="mark">11</div>
      <h1>首次登录 · 初始设置</h1>
      <p class="sub">{{ auth.user?.displayName || auth.user?.username }}，选择职位并设置新密码</p>

      <label>
        <span>职位</span>
        <select v-model="position" :disabled="busy">
          <option v-for="p in positions" :key="p.position" :value="p.position" :disabled="!p.available">
            {{ p.position }}{{ p.limit == null ? '' : `（${p.used}/${p.limit}）` }}{{ p.available ? '' : ' · 已满' }}
          </option>
        </select>
      </label>
      <label v-if="showPosition2">
        <span>第二职位（选填）</span>
        <select v-model="position2" :disabled="busy">
          <option value="">不担任</option>
          <option v-for="p in position2Options" :key="p.position" :value="p.position" :disabled="!p.available">
            {{ p.position }}{{ p.limit == null ? '' : `（${p.used}/${p.limit}）` }}{{ p.available ? '' : ' · 已满' }}
          </option>
        </select>
      </label>
      <label>
        <span>新密码（至少 6 位）</span>
        <input v-model="newPassword" type="password" autocomplete="new-password" :disabled="busy" />
      </label>
      <label>
        <span>确认新密码</span>
        <input v-model="confirmPassword" type="password" autocomplete="new-password" :disabled="busy" />
      </label>

      <p v-if="error" class="err">{{ error }}</p>

      <button class="go" type="submit" :disabled="busy">{{ busy ? '提交中…' : '完成设置' }}</button>
    </form>
  </div>
</template>

<style scoped>
.login-wrap {
  min-height: 100vh;
  display: grid;
  place-items: center;
  padding: 24px;
  background: var(--bg-grad);
}
.login-card {
  width: min(420px, 100%);
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 34px 30px;
  border-radius: var(--radius);
  border: 1px solid var(--line);
  background: var(--panel);
  backdrop-filter: var(--blur);
  box-shadow: var(--shadow-lg);
}
.mark {
  width: 54px;
  height: 54px;
  margin: 0 auto;
  border-radius: 14px;
  display: grid;
  place-items: center;
  font-size: 20px;
  font-weight: 800;
  color: #fff;
  background: var(--accent-grad);
}
h1 {
  margin: 4px 0 0;
  font-size: 19px;
  text-align: center;
}
.sub {
  margin: 0 0 8px;
  text-align: center;
  color: var(--text-dim);
  font-size: 13px;
}
label {
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 13px;
  color: var(--text-dim);
}
label input,
label select {
  padding: 10px 12px;
  border-radius: var(--radius-sm);
  border: 1px solid var(--input-border);
  background: var(--input-bg);
  color: var(--text);
  font-size: 14.5px;
  font-family: inherit;
  outline: none;
}
label input:focus,
label select:focus {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--focus-ring);
}
.err {
  margin: 0;
  color: var(--danger);
  font-size: 13px;
}
.go {
  margin-top: 6px;
  padding: 11px;
  border: none;
  border-radius: var(--radius-sm);
  background: var(--accent-grad);
  color: #fff;
  font-size: 15px;
  font-weight: 700;
  letter-spacing: 0.2em;
  cursor: pointer;
}
.go:disabled {
  opacity: 0.6;
  cursor: wait;
}
</style>
