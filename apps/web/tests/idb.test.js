import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { idbGet, idbSet, idbDel, idbMigrateFromLocalStorage } from '../src/utils/idb.js'
import { fnv1a, hashUsername } from '../src/utils/userhash.js'
import { loadAiHistory, saveAiHistory } from '../src/views/ai/history.js'

// jsdom 不实现 IndexedDB，这里显式关掉它，验证的是「降级路径」：
// IndexedDB 不可用时读写要照常工作，不能把页面搞崩。
describe('IndexedDB 封装（降级路径）', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.stubGlobal('indexedDB', undefined)
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    localStorage.clear()
  })

  it('IndexedDB 不可用时降级到 localStorage，读写照常', async () => {
    await idbSet('k', { a: 1 })
    expect(await idbGet('k')).toEqual({ a: 1 })
    // 降级路径的键名带前缀，不会跟别的键混在一起
    expect(localStorage.getItem('classmemo.idb.k')).toBe('{"a":1}')
  })

  it('存进去的是 JSON 字符串', async () => {
    await idbSet('k', [1, 2])
    expect(localStorage.getItem('classmemo.idb.k')).toBe('[1,2]')
  })

  it('删除之后读不到', async () => {
    await idbSet('k', 'v')
    await idbDel('k')
    expect(await idbGet('k')).toBeUndefined()
    expect(localStorage.getItem('classmemo.idb.k')).toBeNull()
  })

  it('没写过的键返回 undefined', async () => {
    expect(await idbGet('never-written')).toBeUndefined()
  })

  it('localStorage 抛异常时不往外抛', async () => {
    // jsdom 的 Storage 是 Proxy，给 localStorage.setItem 赋值不会生效，
    // 直接把整个 localStorage 换成会抛异常的假货。
    vi.stubGlobal('localStorage', {
      getItem: () => {
        throw new Error('denied')
      },
      setItem: () => {
        throw new Error('denied')
      },
      removeItem: () => {
        throw new Error('denied')
      },
    })
    await expect(idbSet('k', 1)).resolves.toBe(false)
    await expect(idbGet('k')).resolves.toBeUndefined()
  })
})

describe('用户名散列（键名不暴露学号）', () => {
  beforeEach(() => {
    localStorage.clear()
  })

  afterEach(() => {
    vi.unstubAllGlobals()
  })

  it('散列结果不含明文用户名', async () => {
    const h = await hashUsername('stu01')
    expect(h).not.toContain('stu01')
    expect(h.length).toBeGreaterThan(8)
  })

  it('同一用户名结果稳定', async () => {
    expect(await hashUsername('stu01')).toBe(await hashUsername('stu01'))
  })

  it('不同用户名结果不同', async () => {
    expect(await hashUsername('stu01')).not.toBe(await hashUsername('stu02'))
  })

  it('crypto.subtle 不可用时退到 FNV-1a（仍不含明文）', async () => {
    vi.stubGlobal('crypto', {}) // 没有 subtle.digest
    const h = await hashUsername('stu01')
    expect(h.startsWith('fnv1a-')).toBe(true)
    expect(h).not.toContain('stu01')
  })

  it('FNV-1a 兜底本身是确定性的', () => {
    expect(fnv1a('classmemo:key:v1:stu01')).toBe(fnv1a('classmemo:key:v1:stu01'))
    expect(fnv1a('classmemo:key:v1:stu01')).not.toBe(fnv1a('classmemo:key:v1:stu02'))
  })
})

describe('AI 聊天记录迁移', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.stubGlobal('indexedDB', undefined)
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    localStorage.clear()
  })

  it('老的 localStorage 键搬进 IndexedDB 后被删掉', async () => {
    localStorage.setItem('ai-history-stu01', JSON.stringify([{ role: 'user', content: '你好' }]))
    const list = await loadAiHistory('stu01')
    expect(list).toEqual([{ role: 'user', content: '你好' }])
    expect(localStorage.getItem('ai-history-stu01')).toBeNull()
  })

  it('库里已有新记录时不覆盖，但老键照样删掉', async () => {
    await saveAiHistory('stu01', [{ role: 'user', content: '新的' }])
    localStorage.setItem('ai-history-stu01', JSON.stringify([{ role: 'user', content: '旧的' }]))
    const list = await loadAiHistory('stu01')
    expect(list).toEqual([{ role: 'user', content: '新的' }])
    expect(localStorage.getItem('ai-history-stu01')).toBeNull()
  })

  it('没有历史时返回空数组', async () => {
    expect(await loadAiHistory('nobody')).toEqual([])
  })
})
