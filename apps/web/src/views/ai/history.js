// AI 聊天记录的本地存储（按账号隔离）。
//
// 聊天正文是敏感内容：原来放 localStorage，明文可见、还只有 5MB 配额，
// 现在放 IndexedDB（键名 ai-history:<用户名>）。
// 旧版的 localStorage 键只在首次读取时搬一次，搬完就删掉，别让用户丢历史。

import { idbGet, idbSet, idbDel, idbMigrateFromLocalStorage } from '../../utils/idb'

/** 现在的存储键名 */
export function historyKey(username) {
  return 'ai-history:' + String(username || 'anon')
}

/** 旧版的 localStorage 键（一次性迁移用） */
export function legacyHistoryKey(username) {
  return 'ai-history-' + String(username || 'anon')
}

/**
 * 读聊天记录：先把老的 localStorage 数据搬进 IndexedDB（并删掉老键），
 * 再读新位置。返回数组（没有记录时是空数组）。
 */
export async function loadAiHistory(username) {
  try {
    await idbMigrateFromLocalStorage(legacyHistoryKey(username), historyKey(username))
    const v = await idbGet(historyKey(username))
    return Array.isArray(v) ? v : []
  } catch (_) {
    return []
  }
}

/** 写聊天记录；原样返回持久化是否成功，false 不可当作已保存。 */
export function saveAiHistory(username, list) {
  return idbSet(historyKey(username), list)
}

/** 清空聊天记录；新旧键都删除成功才返回 true。 */
export async function clearAiHistory(username) {
  if (!(await idbDel(historyKey(username)))) return false
  try {
    localStorage.removeItem(legacyHistoryKey(username))
    return true
  } catch (_) {
    return false
  }
}
