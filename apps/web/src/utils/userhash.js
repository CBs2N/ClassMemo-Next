// 存储键名里的用户名散列：别让学号直接出现在 localStorage / IndexedDB 的键名里。
//
// 优先 SHA-256（crypto.subtle 只在安全上下文 https / localhost 下可用）；
// 不可用时退到 FNV-1a 32 位 + 固定盐。
// 注意：FNV-1a 不是加密，只是「不让键名直接暴露学号」，挡不住有心人拿常见学号反查。

const SALT = 'classmemo:key:v1:'

/** FNV-1a 32 位散列（确定性，非加密用途） */
export function fnv1a(str) {
  let h = 0x811c9dc5
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i)
    h = Math.imul(h, 0x01000193) >>> 0
  }
  return (h >>> 0).toString(16).padStart(8, '0')
}

/** 当前环境能不能用 SHA-256 */
export function hasSubtleDigest() {
  return typeof globalThis.crypto?.subtle?.digest === 'function'
}

/**
 * 用户名 → 散列（结果里不含原文）。
 * 同一用户名每次结果一致，散列失败也不会退化成明文。
 */
export async function hashUsername(username) {
  const raw = SALT + String(username || 'anon')
  if (hasSubtleDigest()) {
    try {
      const bytes = new TextEncoder().encode(raw)
      const buf = await globalThis.crypto.subtle.digest('SHA-256', bytes)
      return Array.from(new Uint8Array(buf))
        .map((b) => b.toString(16).padStart(2, '0'))
        .join('')
    } catch {
      /* 落到下面的兜底 */
    }
  }
  return 'fnv1a-' + fnv1a(raw)
}
