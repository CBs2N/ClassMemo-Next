import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { fileToDataUrl, readLocalAvatar, writeLocalAvatar } from '../src/api/compat.js'
import { api } from '../src/api/client.js'

// 头像缓存现在存 IndexedDB（键名是散列过的用户名），jsdom 没有 IndexedDB，
// 这里跑的是 localStorage 降级路径。
describe('本地头像缓存', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.stubGlobal('indexedDB', undefined)
  })

  afterEach(() => {
    vi.unstubAllGlobals()
    localStorage.clear()
  })

  it('没存过返回空串', async () => {
    expect(await readLocalAvatar('stu01')).toBe('')
  })

  it('写入后能读回', async () => {
    await writeLocalAvatar('stu01', 'data:image/png;base64,AAAA')
    expect(await readLocalAvatar('stu01')).toBe('data:image/png;base64,AAAA')
  })

  it('键名不含明文用户名', async () => {
    await writeLocalAvatar('stu01', 'A')
    expect(Object.keys(localStorage).some((k) => k.includes('stu01'))).toBe(false)
  })

  it('不同用户互不影响', async () => {
    await writeLocalAvatar('stu01', 'A')
    await writeLocalAvatar('stu02', 'B')
    expect(await readLocalAvatar('stu01')).toBe('A')
    expect(await readLocalAvatar('stu02')).toBe('B')
  })

  it('空用户名也能存取', async () => {
    await writeLocalAvatar('', 'G')
    expect(await readLocalAvatar(undefined)).toBe('G')
  })

  it('传空值表示删除', async () => {
    await writeLocalAvatar('stu01', 'A')
    await writeLocalAvatar('stu01', '')
    expect(await readLocalAvatar('stu01')).toBe('')
  })

  it('老的 localStorage 键会被迁走并删掉', async () => {
    localStorage.setItem('classmemo.avatar.stu01', 'data:image/png;base64,OLD')
    expect(await readLocalAvatar('stu01')).toBe('data:image/png;base64,OLD')
    expect(localStorage.getItem('classmemo.avatar.stu01')).toBeNull()
  })

  it('localStorage 抛异常时不往外抛', async () => {
    // jsdom 的 Storage 是 Proxy，给 localStorage.getItem 赋值不会生效，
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
    expect(await readLocalAvatar('stu01')).toBe('')
  })
})

describe('fileToDataUrl', () => {
  it('把文件读成 data URL', async () => {
    const file = new File(['hello'], 'a.txt', { type: 'text/plain' })
    const url = await fileToDataUrl(file)
    expect(url.startsWith('data:text/plain;base64,')).toBe(true)
    expect(atob(url.split(',')[1])).toBe('hello')
  })

  it('读取失败时 reject', async () => {
    await expect(fileToDataUrl(null)).rejects.toBeInstanceOf(Error)
  })
})
describe('API 请求重试', () => {
  afterEach(() => {
    vi.useRealTimers()
    vi.unstubAllGlobals()
  })

  const response = (status, data = {}) => ({
    status,
    ok: status >= 200 && status < 300,
    text: async () => JSON.stringify(data),
  })

  it('GET 遇到 502/503 时按 250/500ms 最多重试两次', async () => {
    vi.useFakeTimers()
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(response(502))
      .mockResolvedValueOnce(response(503))
      .mockResolvedValueOnce(response(200, { ok: true }))
    vi.stubGlobal('fetch', fetchMock)

    const pending = api.get('/api/retry-test')
    const assertion = expect(pending).resolves.toEqual({ ok: true })
    await vi.advanceTimersByTimeAsync(250)
    expect(fetchMock).toHaveBeenCalledTimes(2)
    await vi.advanceTimersByTimeAsync(500)
    await assertion
    expect(fetchMock).toHaveBeenCalledTimes(3)
  })

  it('GET 网络异常可重试，写操作遇到 503 不重试', async () => {
    vi.useFakeTimers()
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError('network down'))
      .mockResolvedValueOnce(response(200, { ok: true }))
    vi.stubGlobal('fetch', fetchMock)
    const pending = api.get('/api/network-test')
    const assertion = expect(pending).resolves.toEqual({ ok: true })
    await vi.runAllTimersAsync()
    await assertion
    expect(fetchMock).toHaveBeenCalledTimes(2)

    vi.useRealTimers()
    fetchMock.mockResolvedValueOnce(response(503))
    await expect(api.post('/api/write-test', { value: 1 })).rejects.toMatchObject({ status: 503 })
    expect(fetchMock).toHaveBeenCalledTimes(3)
  })

  it('AbortError 不重试', async () => {
    const aborted = new Error('cancelled')
    aborted.name = 'AbortError'
    const fetchMock = vi.fn().mockRejectedValue(aborted)
    vi.stubGlobal('fetch', fetchMock)

    await expect(api.get('/api/abort-test')).rejects.toMatchObject({ name: 'AbortError' })
    expect(fetchMock).toHaveBeenCalledTimes(1)
  })

  it('头像接口返回网页或空用户时不提示上传成功', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValueOnce({ ok: true, status: 200, text: async () => '<html>' })
      .mockResolvedValueOnce(response(200, { ok: true, user: null })))
    for (let i = 0; i < 2; i++) {
      await expect(api.upload('/api/me/avatar', new FormData())).rejects.toThrow('未收到头像保存确认')
    }
  })

  it('老服务器首次登录后按实际账号降级，不能写成访客头像', async () => {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(response(404)))
    const fd = new FormData()
    fd.append('file', new File(['abc'], 'avatar.webp', { type: 'image/webp' }))
    const avatarUser = { username: 'stu02', id: 2 }
    const result = await api.upload('/api/me/avatar', fd, { avatarUser })
    expect(result.localOnly).toBe(true)
    expect(result.user.id).toBe(2)
    expect(await readLocalAvatar('stu02')).toBe('data:image/webp;base64,YWJj')
    await expect(api.upload('/api/me/avatar', fd)).rejects.toMatchObject({ status: 404 })
    localStorage.clear()
  })
})

it('反向代理误返回网页不能当作 API 写入成功', async () => {
  try {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: true, status: 200, text: async () => '<html>offline</html>' }))
    await expect(api.post('/api/memo', {})).rejects.toThrow('响应格式异常')
  } finally {
    vi.unstubAllGlobals()
  }
})
