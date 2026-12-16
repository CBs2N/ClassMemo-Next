// 极小的 IndexedDB 封装：单 store、key → JSON 字符串。
//
// 为什么不用 localStorage：AI 聊天记录、头像 dataURL 这类大块数据放 localStorage
// 会顶到 5MB 配额，写不进去还把整份存储卡死；IndexedDB 配额大得多。
//
// 降级：IndexedDB 不可用时（隐私模式 / 老 WebView / 非安全上下文）自动退回 localStorage，
// 键名加前缀区分；接口形状不变，调用方不用分支。降级路径同样吞掉异常，不能把页面搞崩。

const DB_NAME = 'classmemo'
const DB_VERSION = 1
const STORE = 'kv'
const FALLBACK_PREFIX = 'classmemo.idb.'
// 降级写入/删除会留下待同步标记，避免浏览器重启后读回旧的 IndexedDB 值。
const FALLBACK_PENDING_PREFIX = 'classmemo.idb.pending.'

let dbPromise = null
let idbBroken = false // 一旦失败就不再重试，避免每次读写都白等一次
let idbAvailable = false

/** 打开数据库；拿不到就返回 null（调用方走降级路径） */
function openDb() {
  if (dbPromise) return dbPromise
  dbPromise = new Promise((resolve) => {
    try {
      const idb = globalThis.indexedDB
      if (!idb || typeof idb.open !== 'function') {
        idbBroken = true
        resolve(null)
        return
      }
      const req = idb.open(DB_NAME, DB_VERSION)
      req.onupgradeneeded = () => {
        const db = req.result
        if (!db.objectStoreNames.contains(STORE)) db.createObjectStore(STORE)
      }
      req.onsuccess = () => {
        idbAvailable = true
        resolve(req.result)
      }
      req.onerror = () => {
        idbBroken = true
        resolve(null)
      }
      req.onblocked = () => {
        idbBroken = true
        resolve(null)
      }
    } catch {
      idbBroken = true
      resolve(null)
    }
  })
  return dbPromise
}

function lsGet(key) {
  try {
    return localStorage.getItem(FALLBACK_PREFIX + key)
  } catch {
    return null
  }
}

function lsSet(key, raw) {
  try {
    localStorage.setItem(FALLBACK_PREFIX + key, raw)
    localStorage.setItem(FALLBACK_PENDING_PREFIX + key, 'write')
    return true
  } catch {
    return false
  }
}

function lsClear(key) {
  try {
    localStorage.removeItem(FALLBACK_PREFIX + key)
    localStorage.removeItem(FALLBACK_PENDING_PREFIX + key)
    return true
  } catch {
    return false
  }
}

function lsMarkDelete(key) {
  try {
    localStorage.setItem(FALLBACK_PENDING_PREFIX + key, 'delete')
    localStorage.removeItem(FALLBACK_PREFIX + key)
    return true
  } catch {
    return false
  }
}

function lsPending(key) {
  try {
    return localStorage.getItem(FALLBACK_PENDING_PREFIX + key)
  } catch {
    return null
  }
}

function removeLegacyKey(key) {
  try {
    localStorage.removeItem(key)
    return true
  } catch {
    return false
  }
}

function readIdbRaw(db, key) {
  return new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(STORE, 'readonly')
      const req = tx.objectStore(STORE).get(key)
      req.onsuccess = () => resolve(req.result == null ? null : String(req.result))
      req.onerror = () => reject(req.error || new Error('IndexedDB 读取失败'))
      tx.onabort = () => reject(tx.error || new Error('IndexedDB 读取中断'))
    } catch (error) {
      reject(error)
    }
  })
}

function writeIdbRaw(db, key, raw) {
  return new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(STORE, 'readwrite')
      tx.objectStore(STORE).put(raw, key)
      tx.oncomplete = () => resolve()
      tx.onerror = () => reject(tx.error || new Error('IndexedDB 写入失败'))
      tx.onabort = () => reject(tx.error || new Error('IndexedDB 写入中断'))
    } catch (error) {
      reject(error)
    }
  })
}

function deleteIdbKey(db, key) {
  return new Promise((resolve, reject) => {
    try {
      const tx = db.transaction(STORE, 'readwrite')
      tx.objectStore(STORE).delete(key)
      tx.oncomplete = () => resolve()
      tx.onerror = () => reject(tx.error || new Error('IndexedDB 删除失败'))
      tx.onabort = () => reject(tx.error || new Error('IndexedDB 删除中断'))
    } catch (error) {
      reject(error)
    }
  })
}

/** 读原始字符串；IndexedDB 不可用时走降级路径 */
async function getRaw(key) {
  const fallback = lsGet(key)
  const pending = lsPending(key)
  if (pending === 'delete') {
    if (!idbBroken) {
      const db = await openDb()
      if (db) {
        try {
          await deleteIdbKey(db, key)
          lsClear(key)
        } catch {
          idbBroken = true
        }
      }
    }
    return null
  }
  const fallbackPending = fallback != null && pending === 'write'

  if (!idbBroken) {
    const db = await openDb()
    if (db) {
      try {
        const raw = await readIdbRaw(db, key)
        // 降级写入可能发生在 IndexedDB 中已有旧值之后，待同步值优先，
        // 并在数据库恢复后补写回去，保证重启前后读到同一份数据。
        if (fallbackPending) {
          await writeIdbRaw(db, key, fallback)
          lsClear(key)
          return fallback
        }
        if (raw != null) return raw
        // 兼容旧版本留下的无标记降级值：数据库没有值时仍不能丢失它。
        return fallback
      } catch {
        idbBroken = true
      }
    }
  }
  return fallback
}

/** 写原始字符串；IndexedDB 不可用时走降级路径 */
async function setRaw(key, raw) {
  // 已有待同步值时先更新它。这样即使本次 IndexedDB 写入失败，
  // fallback 也不会比数据库里的旧值更旧。
  const hasPending = lsPending(key) !== null
  if (hasPending && !lsSet(key, raw)) return false

  if (!idbBroken) {
    const db = await openDb()
    if (db) {
      try {
        await writeIdbRaw(db, key, raw)
        // 数据库已成功，清掉可能存在的降级副本；清理失败不影响数据库中的成功写入。
        lsClear(key)
        return true
      } catch {
        idbBroken = true
      }
    }
  }
  return lsSet(key, raw)
}

/** 读取一个键；没有这一条时返回 undefined */
export async function idbGet(key) {
  const raw = await getRaw(key)
  if (raw == null) return undefined
  try {
    return JSON.parse(raw)
  } catch {
    return raw
  }
}

/** 写入一个键（值会被 JSON 序列化） */
export async function idbSet(key, value) {
  try {
    const raw = JSON.stringify(value === undefined ? null : value)
    return await setRaw(key, raw)
  } catch {
    return false
  }
}

/** 删除一个键 */
export async function idbDel(key) {
  let attemptedIdb = false
  let deletedFromIdb = false
  if (!idbBroken) {
    const db = await openDb()
    if (db) {
      attemptedIdb = true
      try {
        await deleteIdbKey(db, key)
        deletedFromIdb = true
      } catch {
        idbBroken = true
      }
    }
  }
  if (deletedFromIdb) {
    // 数据库已删除；本地清理失败时尽量留下墓碑，避免旧降级值重新出现。
    if (lsClear(key)) return true
    lsMarkDelete(key)
    return false
  }
  const idbMayContainData =
    idbAvailable || (globalThis.indexedDB && typeof globalThis.indexedDB.open === 'function')
  if (attemptedIdb || idbMayContainData) {
    // 保留删除墓碑，使当前会话与重启后的读取都不会重新暴露旧的数据库值。
    lsMarkDelete(key)
    return false
  }
  // 从未成功打开 IndexedDB 时，降级存储就是唯一数据源。
  return lsClear(key)
}

/**
 * 一次性迁移：把老的 localStorage 键搬进 IndexedDB，搬完删掉老键。
 * 库里已经有值就不搬（不覆盖新数据），只把老键清掉。
 * 返回 true 表示确实搬了数据。
 */
export async function idbMigrateFromLocalStorage(oldKey, newKey) {
  let raw = null
  try {
    raw = localStorage.getItem(oldKey)
  } catch {
    return false
  }
  if (raw == null) return false
  let value
  try {
    value = JSON.parse(raw)
  } catch {
    value = raw
  }
  let existing
  try {
    existing = await idbGet(newKey)
  } catch {
    return false
  }
  const needsWrite = existing === undefined || existing === null
  if (needsWrite && !(await idbSet(newKey, value))) return false
  // 只有新位置已经确认可读/写时才删除旧键；迁移失败必须保留旧数据。
  if (!removeLegacyKey(oldKey)) return false
  return needsWrite
}
