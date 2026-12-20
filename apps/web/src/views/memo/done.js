import { reactive, computed } from 'vue'
import { api } from '../../api/client'
import { idbGet, idbSet } from '../../utils/idb'
import { hashUsername } from '../../utils/userhash'

/**
 * 打勾状态仓库（Vue3 版，接口与旧版 MemoView 里的 St() 完全一致）：
 *   done    = { 'YYYY-MM-DD/学科': true, 'YYYY-MM-DD/学科/0': true, 'long/12': true }
 *   pending = { 'YYYY-MM-DD': { subjects: { 学科: { done, items, v } }, long: { id: { done, v } } } }
 * pending 是「还没同步到服务端的改动」：断网时留在本地，联网后自动补传。
 *
 * 存储位置：IndexedDB，键名 done:<散列> / pending:<散列>。
 * 键名里的用户名走 SHA-256 散列（crypto.subtle 不可用时退到 FNV-1a），
 * 不再出现明文学号 —— 见 utils/userhash.js。
 */
export function createDoneStore({ getUsername, toast }) {
  const done = reactive({})
  const pending = reactive({})
  let rev = 0 // 版本号：标记 pending 条目有没有被新改动覆盖
  let loadSeq = 0 // 并发加载时只认最后一次
  const timers = new Map() // 每个日期一个重试计时器
  const hashCache = new Map()
  let writeChain = Promise.resolve()
  const owner = String(getUsername() || 'anon')
  let initialized
  let disposed = false
  const active = () => !disposed && owner === String(getUsername() || 'anon')

  const pendingCount = computed(() => {
    let n = 0
    Object.keys(pending).forEach((d) => {
      const p = pending[d] || {}
      n += Object.keys(p.subjects || {}).length + Object.keys(p.long || {}).length
    })
    return n
  })

  /** 用户名 → 散列（同一用户名只算一次） */
  async function userHash() {
    const u = owner
    if (!hashCache.has(u)) hashCache.set(u, hashUsername(u))
    return hashCache.get(u)
  }
  async function doneKey() {
    return 'done:' + (await userHash())
  }
  async function pendingKey() {
    return 'pending:' + (await userHash())
  }

  /** 写存储要串行：连点打勾时不能让后写的先落盘 */
  function queueWrite(fn) {
    writeChain = writeChain.then(fn).catch(() => toast('打勾记录无法保存到本机，请保持联网', 'err'))
    return writeChain
  }

  /** 读本地打勾状态到内存 */
  async function loadDone() {
    const raw = await idbGet(await doneKey())
    Object.keys(done).forEach((k) => delete done[k])
    if (raw && typeof raw === 'object') Object.assign(done, raw)
  }

  /** 把内存里的打勾状态写回存储 */
  function saveDone() {
    return queueWrite(async () => {
      if (!(await idbSet(await doneKey(), { ...done }))) throw new Error('打勾记录写入失败')
    })
  }

  /** 读本地待同步队列到内存 */
  async function loadPending() {
    const raw = await idbGet(await pendingKey())
    Object.keys(pending).forEach((k) => delete pending[k])
    if (raw && typeof raw === 'object') Object.assign(pending, raw)
    Object.values(pending).forEach((e) => {
      if (!e || typeof e !== 'object') return
      if (!e.subjects) e.subjects = {}
      if (!e.long) e.long = {}
    })
  }

  /** 把内存里的待同步队列写回存储 */
  function savePending() {
    return queueWrite(async () => {
      if (!(await idbSet(await pendingKey(), { ...pending }))) throw new Error('待同步记录写入失败')
    })
  }

  /** 取（并补齐）某一天的待同步条目 */
  function ensurePendingDate(date) {
    if (!pending[date] || typeof pending[date] !== 'object') pending[date] = { subjects: {}, long: {} }
    const p = pending[date]
    if (!p.subjects) p.subjects = {}
    if (!p.long) p.long = {}
    return p
  }

  /** 某科已勾选的作业项下标（升序） */
  function checkedItemIndexes(date, subject) {
    const prefix = `${date}/${subject}/`
    return Object.keys(done)
      .filter((k) => k.indexOf(prefix) === 0)
      .map((k) => Number(k.slice(prefix.length)))
      .filter((n) => Number.isInteger(n) && n >= 0)
      .sort((a, b) => a - b)
  }

  /**
   * 合并服务端状态：
   * 服务端为准，本地「还没同步」的改动保留；长作业整块重来（服务端 + 待同步）。
   */
  function applyServerState(date, resp) {
    const prefix = `${date}/`
    const pend = (pending[date] && pending[date].subjects) || {}
    const pendLong = (pending[date] && pending[date].long) || {}
    // 本地有、又没有待同步的：以服务端为准，删掉
    Object.keys(done).forEach((k) => {
      if (k.indexOf(prefix) !== 0) return
      const rest = k.slice(prefix.length).split('/')
      const ps = pend[rest[0]]
      if (ps) {
        if (rest.length === 1) {
          if (ps.done) return
        } else if (Array.isArray(ps.items) && ps.items.indexOf(Number(rest[1])) >= 0) {
          return
        }
      }
      delete done[k]
    })
    // 长作业：先清空，再按服务端 + 待同步重建
    const srvLong = (resp && resp.long) || {}
    Object.keys(done).forEach((k) => {
      if (k.indexOf('long/') === 0) delete done[k]
    })
    Object.keys(srvLong).forEach((k) => {
      if (srvLong[k]) done[`long/${k}`] = true
    })
    // 学科：整科标记 + 逐项下标
    const srvSubjects = (resp && resp.subjects) || {}
    Object.keys(srvSubjects).forEach((k) => {
      const x = srvSubjects[k] || {}
      if (x.done) done[`${date}/${k}`] = true
      ;(Array.isArray(x.items) ? x.items : []).forEach((i) => {
        done[`${date}/${k}/${i}`] = true
      })
    })
    // 待同步的本地改动盖回去
    Object.keys(pendLong).forEach((k) => {
      if (pendLong[k] && pendLong[k].done) done[`long/${k}`] = true
    })
    Object.keys(pend).forEach((k) => {
      const ps = pend[k]
      if (!ps) return
      if (ps.done) done[`${date}/${k}`] = true
      ;(Array.isArray(ps.items) ? ps.items : []).forEach((i) => {
        done[`${date}/${k}/${i}`] = true
      })
    })
  }

  /** 把某天的待同步改动重新盖到 done 上 */
  function applyPending(date) {
    const p = pending[date]
    if (!p) return
    Object.keys(p.subjects || {}).forEach((s) => {
      const k = p.subjects[s] || {}
      const whole = `${date}/${s}`
      if (k.done) done[whole] = true
      else delete done[whole]
      const itemPrefix = `${date}/${s}/`
      Object.keys(done).forEach((x) => {
        if (x.indexOf(itemPrefix) === 0) delete done[x]
      })
      ;(k.items || []).forEach((i) => {
        done[`${date}/${s}/${i}`] = true
      })
    })
    Object.keys(p.long || {}).forEach((id) => {
      const k = `long/${id}`
      if ((p.long[id] || {}).done) done[k] = true
      else delete done[k]
    })
  }

  /** 长作业待同步条目按版本号顺序重放 */
  function applyLongPending() {
    const list = []
    Object.keys(pending).forEach((d) => {
      const b = (pending[d] && pending[d].long) || {}
      Object.keys(b).forEach((id) => list.push({ id, p: b[id] || {} }))
    })
    list.sort((a, b) => (a.p.v || 0) - (b.p.v || 0))
    list.forEach(({ id, p }) => {
      const k = `long/${id}`
      if (p.done) done[k] = true
      else delete done[k]
    })
  }

  /**
   * 旧版（legacy 压缩产物）把打勾状态写在 localStorage 的 '<用户名>:done' / '<用户名>:pending'，
   * 键名是明文学号。线上路由仍指向 legacy 产物，这两个键暂时归它所有 ——
   * 所以这里只读地导入一次，不删老键（删了线上用户的打勾记录就没了）。
   * 新写入一律走 IndexedDB 的散列键名。
   */
  async function importLegacyLocal() {
    const u = owner
    let rawDone = null
    let rawPending = null
    try {
      rawDone = localStorage.getItem(u + ':done')
      rawPending = localStorage.getItem(u + ':pending')
    } catch {
      return
    }
    if (rawDone) {
      let obj = null
      try {
        obj = JSON.parse(rawDone)
      } catch {
        obj = null
      }
      if (obj && typeof obj === 'object') {
        const existing = await idbGet(await doneKey())
        if (existing == null) await idbSet(await doneKey(), obj)
      }
    }
    if (rawPending) {
      let obj = null
      try {
        obj = JSON.parse(rawPending)
      } catch {
        obj = null
      }
      if (obj && typeof obj === 'object') {
        const existing = await idbGet(await pendingKey())
        if (existing == null) await idbSet(await pendingKey(), obj)
      }
    }
  }

  /** 某科打勾 → 记一条待同步 */
  function markSubjectPending(date, subject) {
    const p = ensurePendingDate(date)
    p.subjects[subject] = {
      done: !!done[`${date}/${subject}`],
      items: checkedItemIndexes(date, subject),
      v: ++rev,
    }
    savePending()
  }

  /** 长作业打勾 → 记一条待同步 */
  function markLongPending(date, longId) {
    // 长作业跨天共享，旧日期的失败重试不能反转今天的取消操作。
    for (const [day, entry] of Object.entries(pending)) {
      if (date === day || !entry.long[longId]) continue
      delete entry.long[longId]
      if (!Object.keys(entry.subjects).length && !Object.keys(entry.long).length) {
        clearRetryTimer(day)
        delete pending[day]
      }
    }
    const p = ensurePendingDate(date)
    p.long[String(longId)] = { done: !!done[`long/${longId}`], v: ++rev }
    savePending()
  }

  function clearRetryTimer(date) {
    const t = timers.get(date)
    if (t && t.timer) clearTimeout(t.timer)
    timers.delete(date)
  }

  /** 同步失败后退避重试，最多 3 次 */
  function scheduleRetry(date) {
    const t = timers.get(date)
    if (t && t.timer) return
    const count = t ? t.count : 0
    if (count >= 3) return
    const timer = setTimeout(() => {
      timers.set(date, { timer: null, count: count + 1 })
      queueFlush(date)
    }, 5000)
    timers.set(date, { timer, count })
  }

  /** 把某天的待同步条目发给服务端 */
  async function flush(date) {
    const p = pending[date]
    if (!p || !active()) return
    let failed = false
    for (const s of Object.keys(p.subjects || {})) {
      if (!active()) return
      const v = p.subjects[s]
      if (!v) continue
      try {
        const result = await api.post('/api/homework-done', {
          date,
          subject: s,
          done: !!v.done,
          items: v.items || [],
        })
        if (result?.ok !== true) throw new Error('未收到打勾确认')
        if (p.subjects[s] && p.subjects[s].v === v.v) delete p.subjects[s]
      } catch {
        failed = true
      }
    }
    for (const id of Object.keys(p.long || {})) {
      if (!active()) return
      const v = p.long[id]
      if (!v) continue
      try {
        const result = await api.post('/api/homework-done', { date, longId: id, done: !!v.done })
        if (result?.ok !== true) throw new Error('未收到打勾确认')
        if (p.long[id] && p.long[id].v === v.v) delete p.long[id]
      } catch {
        failed = true
      }
    }
    if (!active() || pending[date] !== p) return
    const left = Object.keys(p.subjects || {}).length + Object.keys(p.long || {}).length
    if (!left) delete pending[date]
    await savePending()
    if (failed && left && active()) scheduleRetry(date)
    else clearRetryTimer(date)
    if (!failed && pendingCount.value === 0) toast('打勾记录已同步 ✓', 'ok')
  }

  /** 排队同步（串行，避免并发打乱顺序） */
  let flushChain = Promise.resolve()
  function queueFlush(date) {
    flushChain = flushChain.then(() => flush(date)).catch((e) => toast(e.message, 'err'))
    return flushChain
  }

  async function initialize() {
    await importLegacyLocal()
    await loadDone()
    await loadPending()
    // 只初始化一次，避免推送触发的读取用旧磁盘快照覆盖刚刚点下的勾。
    const latest = new Map()
    for (const [day, entry] of Object.entries(pending)) {
      applyPending(day)
      for (const item of [...Object.values(entry.subjects), ...Object.values(entry.long)]) rev = Math.max(rev, item.v || 0)
      for (const [id, item] of Object.entries(entry.long)) {
        const prev = latest.get(id)
        if (prev && prev.v > (item.v || 0)) delete entry.long[id]
        else {
          if (prev) delete pending[prev.day].long[id]
          latest.set(id, { day, v: item.v || 0 })
        }
      }
    }
    applyLongPending()
    for (const day of Object.keys(pending)) queueFlush(day)
  }

  /** 载入某天的打勾状态：本地 → 服务端 → 合并 → 落盘 */
  async function loadDoneState(date) {
    const seq = ++loadSeq
    initialized ??= initialize()
    await initialized
    if (!active() || seq !== loadSeq) return
    const localRev = rev
    const snapshot = Object.entries(pending).map(([day, p]) => [day, { ...p.subjects }, { ...p.long }])
    let server = null
    try {
      server = await api.get(`/api/homework-done?date=${encodeURIComponent(date)}`)
    } catch {
      return
    }
    if (!active() || seq !== loadSeq) return
    // 缺少状态或日期不匹配时保留本地记录，不能当成「全部取消」。
    if (!server?.subjects || typeof server.subjects !== 'object' || Array.isArray(server.subjects)) return
    if (server.date != null && server.date !== date) return
    if (!server.long || typeof server.long !== 'object' || Array.isArray(server.long)) return
    // 请求在途时若有写入已完成，旧响应不能覆盖已从待传队列移除的最新值。
    if (localRev !== rev || snapshot.some(([day, subjects, long]) =>
      Object.keys(subjects).some((s) => subjects[s] !== pending[day]?.subjects[s]) ||
      Object.keys(long).some((id) => long[id] !== pending[day]?.long[id]))) return loadDoneState(date)
    applyServerState(date, server)
    applyPending(date)
    applyLongPending()
    saveDone()
  }

  /** 手动重试：把还没同步的日期再发一遍 */
  function retryPendingSync() {
    const dates = Object.keys(pending)
    if (dates.length) {
      toast('正在重试同步…', 'info')
      dates.forEach((d) => queueFlush(d))
    }
  }

  return {
    dispose() {
      disposed = true
      for (const date of timers.keys()) clearRetryTimer(date)
    },
    done,
    pending,
    pendingCount,
    loadDone,
    saveDone,
    checkedItemIndexes,
    loadDoneState,
    markSubjectPending,
    markLongPending,
    queueFlush,
    retryPendingSync,
  }
}
