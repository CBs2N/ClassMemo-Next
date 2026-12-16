// 本地头像缓存：老服务端没有 /api/me/avatar 时，头像只能存在本机。
// 存 IndexedDB 而不是 localStorage：头像 dataURL 动辄几百 KB，
// localStorage 只有 5MB 配额，几张就写不进去了。
// 键名用散列后的用户名，localStorage / IndexedDB 里都不留明文学号。
import { idbGet, idbSet, idbDel, idbMigrateFromLocalStorage } from '../utils/idb'
import { hashUsername } from '../utils/userhash'

// 旧版的 localStorage 键（明文学号）：只在首次读取时搬一次，搬完就删掉
const legacyKey = (username) => 'classmemo.avatar.' + String(username || 'guest')

async function key(username) {
  return 'avatar:' + (await hashUsername(username))
}

/** 读本机缓存的头像；没存过返回空串 */
export async function readLocalAvatar(username) {
  try {
    const k = await key(username)
    // 一次性迁移：老的 localStorage 键搬进 IndexedDB 后删掉
    await idbMigrateFromLocalStorage(legacyKey(username), k)
    const v = await idbGet(k)
    return typeof v === 'string' ? v : ''
  } catch {
    return ''
  }
}

/** 写本机缓存的头像；传空串表示删除 */
export async function writeLocalAvatar(username, dataUrl) {
  const k = await key(username)
  const saved = dataUrl ? await idbSet(k, dataUrl) : await idbDel(k)
  if (!saved) throw new Error('本机头像保存失败，请检查浏览器存储权限和剩余空间')
  try {
    localStorage.removeItem(legacyKey(username))
  } catch (error) {
    console.warn('未能清理旧头像缓存', error)
  }
}

export function fileToDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result || ''))
    reader.onerror = () => reject(new Error('图片读取失败'))
    reader.readAsDataURL(file)
  })
}
