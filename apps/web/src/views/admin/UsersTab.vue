<script setup>
// 用户管理：表格 + 创建（仅超管）/ 重置 / 设权限 / 性别即改 / 删除（输账号二次确认）
// + 职位名额面板（仅电教委员）。
import { ref, computed, watch, inject, onMounted } from 'vue'
import { api } from '../../api/client'
import { useAuthStore } from '../../stores/auth'
import { useUiStore } from '../../stores/ui'
import BaseModal from '../../components/BaseModal.vue'
import { actionText } from './action-names'

const auth = useAuthStore()
const ui = useUiStore()
const bumpSaved = inject('adminBumpSaved', () => {})

const users = ref([])
const loading = ref(true)

async function load() {
  loading.value = true
  try {
    const r = await api.get('/api/admin/users')
    users.value = r.users || []
  } catch (e) {
    ui.toast(e.message, 'err')
  } finally {
    loading.value = false
  }
}
onMounted(load)

// ---------- 展示辅助 ----------
function roleTag(level) {
  if (level === 2) return { cls: 'err', text: '超级管理员' }
  if (level === 1) return { cls: 'warn', text: '管理员' }
  if (level === 0) return { cls: 'dim', text: '普通用户' }
  return { cls: 'dim', text: '未设置' }
}
// '2026/9/18 20:54:57' → '9/18 20:54'；不是这个格式就原样返回
function shortTime(s) {
  // 用 [0-9] 而不是 \d：字符类不会被转义坑
  const m = String(s).match(/^([0-9]{4})\/([0-9]{1,2})\/([0-9]{1,2})[ T]([0-9]{1,2}):([0-9]{2})/)
  return m ? `${m[2]}/${m[3]} ${m[4]}:${m[5]}` : String(s)
}
/* 「最后访问」这一格：显示操作日志里最新一条动作的时间，
 * 悬停看具体做了什么 + 最后登录时间（会话能挂 7 天，只看登录时间看不出谁在用）。 */
function lastSeenText(u) {
  const t = u.last_seen_at || u.last_login_at || ''
  return t ? shortTime(t) : '从未访问'
}
function lastSeenTip(u) {
  const seen = u.last_seen_at || ''
  const login = u.last_login_at || ''
  const t = seen || login
  if (!t) return ''
  const tip = []
  if (seen) tip.push('最后动作：' + actionText(u.last_seen_action))
  if (login && login !== seen) tip.push('最后登录：' + login)
  return t + '　' + (tip.join(' ／ ') || '仅登录记录')
}
function posText(u) {
  return [u.position, u.position2].filter(Boolean).join(' · ')
}
function genderText(g) {
  if (g === 'male') return '男'
  if (g === 'female') return '女'
  return '—'
}

// ---------- 性别：表格内下拉即改 ----------
async function setGender(u, gender) {
  try {
    await api.post('/api/admin/set-gender', { userId: u.id, gender })
    u.gender = gender
    ui.toast('已修改 ' + u.display_name + ' 的性别')
  } catch (e) {
    ui.toast(e.message, 'err')
    load() // 失败时拉回服务端真值，避免界面停留在没生效的选择上
  }
}

// ---------- 结果展示弹窗（创建/重置共用，密码一次性显示 + 复制） ----------
const result = ref(null) // {title, lead, user, pwd}
const pwdRef = ref(null)
function showResult(title, lead, displayName, username, password) {
  result.value = { title, lead, user: `${displayName}（${username}）`, pwd: password }
}
function copyPwd() {
  const el = pwdRef.value
  if (!el) return
  el.focus()
  el.select()
  el.setSelectionRange(0, 99999)
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  if (ok) ui.toast('已复制到剪贴板')
  else if (navigator.clipboard) {
    navigator.clipboard.writeText(el.value).then(
      () => ui.toast('已复制到剪贴板'),
      () => ui.toast('复制失败，请手动复制', 'err')
    )
  } else ui.toast('复制失败，请手动复制', 'err')
}

// ---------- 创建用户（仅超管） ----------
const createOpen = ref(false)
const newName = ref('')
const newSid = ref('')
const createErr = ref('')
async function createUser() {
  createErr.value = ''
  const name = newName.value.trim()
  const studentId = newSid.value.trim()
  if (!name || !studentId) {
    createErr.value = '请输入姓名和学号'
    return
  }
  try {
    const r = await api.post('/api/admin/create-user', { name, studentId })
    createOpen.value = false
    showResult('创建成功', '已创建账号，初始密码（请转告该同学）：', r.displayName, r.username, r.password)
    newName.value = ''
    newSid.value = ''
    await load()
    bumpSaved()
  } catch (e) {
    createErr.value = e.message
  }
}

// ---------- 重置（confirm + 新密码一次性显示） ----------
async function resetUser(u) {
  const ok = await ui.confirm(
    `确定重置「${u.display_name}」的账号吗？该账号将恢复到首次登录前状态（清空职位与角色），并生成新的初始密码。`,
    true
  )
  if (!ok) return
  try {
    const r = await api.post('/api/admin/reset-user', { userId: u.id })
    showResult('重置成功', '已重置为首次登录前状态，新初始密码：', r.displayName, r.username, r.newPassword)
    await load()
    bumpSaved()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}

// ---------- 删除（输入账号二次确认，防误删） ----------
const delTarget = ref(null)
const delInput = ref('')
function openDelete(u) {
  delTarget.value = u
  delInput.value = ''
}
async function doDelete() {
  const u = delTarget.value
  if (!u) return
  if (delInput.value.trim() !== u.username) {
    ui.toast('输入的账号不一致，已取消删除', 'err')
    return
  }
  try {
    await api.del(`/api/admin/users/${u.id}`)
    ui.toast('账号已删除')
    delTarget.value = null
    await load()
  } catch (e) {
    ui.toast(e.message, 'err')
  }
}

// ---------- 设权限（仅超管；职位下拉用 /api/admin/positions 名额） ----------
const roleOpen = ref(false)
const roleUser = ref(null)
const positions = ref([])
const rolePos = ref('')
const rolePos2 = ref('')
const roleErr = ref('')
let roleRequest = 0
async function openRole(u) {
  roleErr.value = ''
  const request = ++roleRequest
  try {
    const r = await api.get(`/api/admin/positions?userId=${encodeURIComponent(u.id)}`)
    if (request !== roleRequest) return
    positions.value = r.positions || []
  } catch (e) {
    if (request !== roleRequest) return
    ui.toast(e.message, 'err')
    return
  }
  roleUser.value = u
  rolePos.value = u.position || ''
  rolePos2.value = u.position2 || ''
  roleOpen.value = true
}
// 第二职位下拉不含主职位（不能同一个职位占两格）
const rolePos2Options = computed(() => positions.value.filter((p) => p.position !== rolePos.value))
watch(rolePos, () => {
  if (rolePos2.value === rolePos.value) rolePos2.value = ''
})
function posLabel(p) {
  const label = p.limit === null ? p.position : `${p.position}（${p.used}/${p.limit}）`
  return p.available ? label : label + ' · 已满'
}
async function submitRole() {
  roleErr.value = ''
  try {
    await api.post('/api/admin/set-role', {
      userId: roleUser.value.id,
      position: rolePos.value,
      position2: rolePos2.value,
    })
    ui.toast('权限已更新')
    roleOpen.value = false
    await load()
    bumpSaved()
  } catch (e) {
    roleErr.value = e.message
  }
}

// ---------- 职位名额（仅电教委员） ----------
/* 名额默认值在服务端 positions.js，改过的覆盖值存 settings.positionLimits。
 * 这里只把 GET /api/position-limits 的合并结果画出来，不在前端另算。
 * 「我不是以上职位」不限名额（limit=null）不可改；名额不得小于已用（服务端校验）。 */
const lim = ref(null)
const limInputs = ref({})
const limMsg = ref('')
const limSaving = ref(false)
async function loadLimits() {
  try {
    renderLimits(await api.get('/api/position-limits'))
  } catch (e) {
    limMsg.value = e.message
  }
}
function renderLimits(r) {
  lim.value = r
  const inputs = {}
  for (const row of limitRowsOf(r)) {
    if (row.canEdit) inputs[row.pos] = String(r.limits[row.pos] ?? '')
  }
  limInputs.value = inputs
}
function limitRowsOf(r) {
  const limits = (r && r.limits) || {}
  const used = (r && r.used) || {}
  const order = Array.isArray(r && r.order) && r.order.length ? r.order : Object.keys(limits)
  const editable = new Set(Array.isArray(r && r.configurable) ? r.configurable : [])
  return order.map((p) => {
    const u = used[p] || 0
    const limit = limits[p]
    const canEdit = limit !== null && limit !== undefined && editable.has(p)
    return { pos: p, used: u, limit, canEdit, over: canEdit && u > limit }
  })
}
const limitRows = computed(() => (lim.value ? limitRowsOf(lim.value) : []))
async function saveLimits() {
  const out = {}
  for (const row of limitRows.value) {
    if (!row.canEdit) continue
    const v = String(limInputs.value[row.pos] ?? '').trim()
    // 非法输入原样发给服务端，由服务端给出统一的错误原话，前端不自己编
    out[row.pos] = /^[0-9]+$/.test(v) ? parseInt(v, 10) : v
  }
  limMsg.value = ''
  limSaving.value = true
  try {
    const r = await api.put('/api/position-limits', { limits: out })
    renderLimits(r)
    limMsg.value = '✓ 已保存，新名额立即生效'
    ui.toast('职位名额已保存')
    bumpSaved()
  } catch (e) {
    limMsg.value = e.message
  } finally {
    limSaving.value = false
  }
}
onMounted(() => {
  if (auth.isElecAdmin) loadLimits()
})
</script>

<template>
  <div>
    <div class="section-row">
      <div class="section-title">用户</div>
      <button v-if="auth.isSuper" class="btn primary" @click="createOpen = true">＋ 创建用户</button>
    </div>

    <div class="card pad-0 table-wrap">
      <table class="table">
        <thead>
          <tr>
            <th>姓名</th><th>账号</th><th>学号</th><th>职位</th>
            <th>角色</th><th>状态</th><th>性别</th><th>最后访问</th><th>操作</th>
          </tr>
        </thead>
        <tbody>
          <tr v-if="loading">
            <td colspan="9" class="muted center">加载中…</td>
          </tr>
          <tr v-else-if="!users.length">
            <td colspan="9" class="muted center">暂无用户</td>
          </tr>
          <tr v-for="u in users" :key="u.id">
            <td class="nowrap">{{ u.display_name }}</td>
            <td class="nowrap"><code>{{ u.username }}</code></td>
            <td class="nowrap">{{ u.student_id }}</td>
            <td class="nowrap" :title="posText(u)">{{ posText(u) || '—' }}</td>
            <td class="nowrap">
              <span class="tag" :class="roleTag(u.role_level).cls">{{ roleTag(u.role_level).text }}</span>
            </td>
            <td class="nowrap">
              <!-- setup_done 由服务端算：设过密码就不再算"待首次设置" -->
              <span v-if="!u.setup_done" class="tag dim">待首次设置</span>
              <span v-else class="tag dim">正常</span>
            </td>
            <td class="nowrap">
              <!-- 只有超管能改别人的性别；其余管理员只读，避免"谁都能改全班性别" -->
              <select
                v-if="auth.isSuper"
                class="select gender-sel"
                :value="u.gender || ''"
                @change="setGender(u, $event.target.value)"
              >
                <option value="">—</option>
                <option value="male">男</option>
                <option value="female">女</option>
              </select>
              <span v-else>{{ genderText(u.gender) }}</span>
            </td>
            <td class="nowrap seen-cell" :title="lastSeenTip(u)">{{ lastSeenText(u) }}</td>
            <td class="ops">
              <div class="ops-row">
                <button v-if="auth.isSuper" class="btn danger sm" @click="resetUser(u)">重置</button>
                <button v-if="auth.isSuper && (u.role_level || 0) < 2" class="btn sm" @click="openRole(u)">设权限</button>
                <button
                  v-if="auth.isSuper && u.id !== auth.user.id && (u.role_level || 0) < 2"
                  class="btn danger sm"
                  @click="openDelete(u)"
                >删除</button>
                <span v-if="!auth.isSuper" class="muted">—</span>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- 职位名额（仅电教委员）。没改过的职位一直跟着系统默认值走 -->
    <div v-if="auth.isElecAdmin" class="card limits">
      <div class="section-title">职位名额</div>
      <div class="tip">
        每个职位最多几人，保存立即生效。「我不是以上职位」不限额。名额不能小于已选人数。
      </div>
      <div class="table-wrap">
        <table v-if="limitRows.length" class="table">
          <thead>
            <tr><th>职位</th><th>已用 / 名额</th><th style="width: 130px">名额</th></tr>
          </thead>
          <tbody>
            <tr v-for="row in limitRows" :key="row.pos">
              <td>
                {{ row.pos }}
                <span v-if="row.over" class="tag warn">已超编</span>
              </td>
              <td>{{ row.used }} / {{ row.canEdit ? row.limit : (row.limit == null ? '不限' : row.limit) }}</td>
              <td>
                <input
                  v-if="row.canEdit"
                  v-model="limInputs[row.pos]"
                  class="input"
                  type="number"
                  min="1"
                  max="999"
                  step="1"
                />
                <input v-else class="input" disabled :value="row.limit == null ? '不限' : row.limit" />
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <button class="btn primary wide" :disabled="limSaving" @click="saveLimits">保存职位名额</button>
      <div v-if="limMsg" class="msg" :class="{ ok: limMsg.startsWith('✓') }">{{ limMsg }}</div>
    </div>

    <!-- 创建用户 -->
    <BaseModal v-model="createOpen" title="创建用户" width="460px">
      <div class="field">
        <label>姓名</label>
        <input v-model="newName" class="input" placeholder="如：张小明" />
      </div>
      <div class="field">
        <label>学号</label>
        <input v-model="newSid" class="input" placeholder="如：08" @keydown.enter="createUser" />
      </div>
        <div class="tip">账号按「拼音首字母 + 学号」生成，初始密码随机 8 位，仅显示一次。</div>
      <div v-if="createErr" class="msg err">{{ createErr }}</div>
      <template #footer>
        <button class="btn primary" @click="createUser">创建</button>
      </template>
    </BaseModal>

    <!-- 设权限 -->
    <BaseModal v-model="roleOpen" title="设置权限" width="460px">
      <div class="field">
        <label>用户</label>
        <input class="input" readonly :value="roleUser ? roleUser.display_name : ''" />
      </div>
      <div class="field">
        <label>职位（决定角色等级）</label>
        <select v-model="rolePos" class="select">
          <option v-for="p in positions" :key="p.position" :value="p.position" :disabled="!p.available">
            {{ posLabel(p) }}
          </option>
        </select>
      </div>
      <div class="field">
        <label>第二职位（可选，名额各占一个）</label>
        <select v-model="rolePos2" class="select">
          <option value="">（不选）</option>
          <option
            v-for="p in rolePos2Options"
            :key="p.position"
            :value="p.position"
            :disabled="!p.available"
          >
            {{ posLabel(p) }}
          </option>
        </select>
      </div>
      <div class="tip">
        班主任、电教委员为超管；班长、团支书、学习委员、课代表为管理员；其余为普通用户。双职位权限取并集，名额各占一个。
      </div>
      <div v-if="roleErr" class="msg err">{{ roleErr }}</div>
      <template #footer>
        <button class="btn primary" @click="submitRole">保存</button>
      </template>
    </BaseModal>

    <!-- 删除账号：输入账号二次确认 -->
    <BaseModal :model-value="!!delTarget" title="删除账号" width="460px"
      @update:model-value="delTarget = null">
      <div v-if="delTarget">
        <div class="msg err">⚠️ 永久删除账号，会话立即注销，不可恢复。</div>
        <p class="muted">姓名：{{ delTarget.display_name }}　账号：{{ delTarget.username }}</p>
        <div class="field">
          <label>输入账号 {{ delTarget.username }} 确认删除</label>
          <input v-model="delInput" class="input" autocomplete="off" @keydown.enter="doDelete" />
        </div>
      </div>
      <template #footer>
        <button class="btn" @click="delTarget = null">取消</button>
        <button class="btn danger" @click="doDelete">永久删除</button>
      </template>
    </BaseModal>

    <!-- 创建/重置结果：密码一次性显示 + 复制 -->
    <BaseModal :model-value="!!result" :title="result ? result.title : ''" width="440px"
      @update:model-value="result = null">
      <div v-if="result">
        <p>{{ result.lead }}</p>
        <p>账号：<b>{{ result.user }}</b></p>
        <div class="field">
          <label>密码</label>
          <div class="row">
            <input ref="pwdRef" class="input pwd" readonly :value="result.pwd" />
            <button class="btn" @click="copyPwd">复制</button>
          </div>
        </div>
      </div>
    </BaseModal>
  </div>
</template>

<style scoped>
.section-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
  margin-bottom: 12px;
}

.section-title {
  font-size: 15px;
  font-weight: 800;
}

.table-wrap {
  overflow-x: auto;
  margin-bottom: 16px;
}

.nowrap {
  white-space: nowrap;
}

.center {
  text-align: center;
}

/* 操作列：按钮排版交给内层 .ops-row。
 * 之前直接给 <td> 设 display:flex，单元格就不再是表格单元格了 ——
 * 浏览器给这一行算高度时按 flex 容器算，行与行之间的分割线因此错位断开。 */
.ops-row {
  display: flex;
  gap: 6px;
  flex-wrap: nowrap;   /* 移动端也保持一行，避免三个按钮各占一行把表格撑高 */
  white-space: nowrap;
  align-items: center;
}

.ops-row .btn {
  padding-left: 8px;
  padding-right: 8px;
}

.gender-sel {
  width: auto;
  padding: 3px 8px;
  font-size: 12.5px;
}

.seen-cell {
  font-size: 12px;
  color: var(--text-dim);
  cursor: default;
}

.tag.dim {
  background: var(--hover);
  color: var(--text-dim);
}

.limits {
  margin-top: 8px;
}

.tip {
  font-size: 12.5px;
  color: var(--text-dim);
  background: var(--hover);
  border: 1px solid var(--line);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
  margin: 10px 0;
  line-height: 1.7;
}

.msg {
  margin-top: 10px;
  font-size: 13px;
  color: var(--danger);
}

.msg.ok {
  color: var(--ok);
}

.msg.err {
  color: var(--danger);
}

.btn.wide {
  width: 100%;
  margin-top: 12px;
}

.pwd {
  flex: 1;
  font-size: 18px;
  font-family: ui-monospace, Consolas, monospace;
}

.field {
  margin-bottom: 12px;
}
</style>
