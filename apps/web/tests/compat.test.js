import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { fileToDataUrl, readLocalAvatar, writeLocalAvatar } from '../src/api/compat.js'
import { api } from '../src/api/client.js'

describe('本地头像缓存', () => {
  beforeEach(() => {
    localStorage.clear()
  })

  it('没存过返回空串', () => {
    expect(readLocalAvatar('stu01')).toBe('')
  })

  it('写入后能读回，键名带用户名', () => {
    writeLocalAvatar('stu01', 'data:image/png;base64,AAAA')
    expect(readLocalAvatar('stu01')).toBe('data:image/png;base64,AAAA')
    expect(localStorage.getItem('classmemo.avatar.stu01')).toBe('data:image/png;base64,AAAA')
  })

  it('不同用户互不影响', () => {
    writeLocalAvatar('stu01', 'A')
    writeLocalAvatar('stu02', 'B')
    expect(readLocalAvatar('stu01')).toBe('A')
    expect(readLocalAvatar('stu02')).toBe('B')
  })

  it('空用户名落到 guest', () => {
    writeLocalAvatar('', 'G')
    expect(localStorage.getItem('classmemo.avatar.guest')).toBe('G')
    expect(readLocalAvatar(undefined)).toBe('G')
  })

  it('传空值表示删除', () => {
    writeLocalAvatar('stu01', 'A')
    writeLocalAvatar('stu01', '')
    expect(readLocalAvatar('stu01')).toBe('')
    expect(localStorage.getItem('classmemo.avatar.stu01')).toBeNull()
  })

  it('localStorage 抛异常时不往外抛', () => {
    const original = localStorage.getItem
    localStorage.getItem = () => {
      throw new Error('denied')
    }
    try {
      expect(readLocalAvatar('stu01')).toBe('')
    } finally {
      localStorage.getItem = original
    }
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
})
