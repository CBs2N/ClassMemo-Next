// 主页共享数据缓存：今日日期 / 备忘录 / 打勾 / 值日。
// 「今日作业」和「学期进度」共用同一次 /api/memo 请求（与旧版 home.js 一致）；
// 请求失败就清掉缓存，下次进入（或收到实时消息重渲染）还能重试，不会被一个失败的 promise 卡死。
// 缓存以「本地自然日」为界：页面一直开着跨过零点后，第二次取数必须重新请求，不能吃昨天的数据。
import { api } from '../../api/client'

let todayDate = ''
let todayPromise = null
let memoPromise = null
let donePromise = null
let dutyPromise = null
let cachedDay = '' // 主页缓存所属的本地日期，用于跨天失效
let cachedPeriod = ''

/** 本地时区的 YYYY-MM-DD（不能用 toISOString：那是 UTC，早上 8 点前会差一天） */
export function todayLocal() {
  const d = new Date()
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
}

// 与后端 DAILY_RESET_HOUR 对齐。这里只判断缓存何时过期，实际日期由 /api/today 决定。
export function memoPeriod() {
  return todayLocal() + (new Date().getHours() < 8 ? '/early' : '/day')
}

export function invalidateTodayCache() {
  todayPromise = null
  todayDate = ''
  invalidateMemoCache()
}

/** 跨零点更新所有数据，跨 8 点只更新作业和打勾。 */
function ensureCurrentDay() {
  const day = todayLocal()
  if (cachedDay !== day) {
    invalidateHomeCache()
    cachedDay = day
  }
  const period = memoPeriod()
  if (cachedPeriod !== period) {
    invalidateTodayCache()
    cachedPeriod = period
  }
}

export function getToday() {
  ensureCurrentDay()
  if (!todayPromise) {
    const p = api
      .get('/api/today')
      .then((t) => {
        const d = (t && t.date) || ''
        // 只认当前这一发：跨天/失效后旧请求晚到，不能把新日期盖回去
        if (todayPromise === p) todayDate = d
        return d
      })
      .catch((e) => {
        // 只清自己：并发时新请求可能已经替换了 todayPromise
        if (todayPromise === p) todayPromise = null
        throw e
      })
    todayPromise = p
  }
  return todayPromise
}

/** 已解析出的今日日期（未加载完时为空串） */
export function getTodayDate() {
  return todayDate
}

export function getMemo() {
  ensureCurrentDay()
  if (!memoPromise) {
    const p = getToday()
      .then((date) => api.get('/api/memo' + (date ? '?date=' + encodeURIComponent(date) : '')))
      .catch((e) => {
        if (memoPromise === p) memoPromise = null
        throw e
      })
    memoPromise = p
  }
  return memoPromise
}

export function getDone() {
  ensureCurrentDay()
  if (!donePromise) {
    const p = getToday()
      .then((date) => {
        if (!date) throw new Error('无法获取今日日期，请刷新重试')
        return api.get('/api/homework-done?date=' + encodeURIComponent(date))
      })
      .catch((e) => {
        if (donePromise === p) donePromise = null
        throw e
      })
    donePromise = p
  }
  return donePromise
}

/**
 * 打勾状态会被备忘录页改写，不能吃永久缓存。
 * 首页每次进入 / 页面重新可见 / 收到打勾事件时都调这个，保证划线和"已完成"立刻跟上。
 */
export function refreshDone() {
  donePromise = null
  return getDone()
}

/** 作业内容变了：只重拉备忘录与完成状态，今天日期和值日不受影响 */
export function invalidateMemoCache() {
  memoPromise = null
  donePromise = null
}

export function invalidateDoneCache() {
  donePromise = null
}

export function invalidateDutyCache() {
  dutyPromise = null
}

/** 作业内容或打勾整体变了：让首页缓存失效（四个 promise 全清，含 today） */
export function invalidateHomeCache() {
  invalidateTodayCache()
  dutyPromise = null
  cachedPeriod = ''
  cachedDay = ''
}

export function getDuty() {
  ensureCurrentDay()
  if (!dutyPromise) {
    const p = api.get('/api/duty').catch((e) => {
      if (dutyPromise === p) dutyPromise = null
      throw e
    })
    dutyPromise = p
  }
  return dutyPromise
}
