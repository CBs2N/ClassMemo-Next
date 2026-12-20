import { afterEach, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { api } from '../src/api/client'
import { useUnreadStore } from '../src/stores/unread'
import { useAuthStore } from '../src/stores/auth'
import { connectWs, disconnectWs } from '../src/ws'
import { h as onReconnect, o as onEvent } from '../src/legacy/runtime.js'

afterEach(() => {
  disconnectWs()
  vi.restoreAllMocks()
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

it('旧版页面接收主连接的推送、断线补拉并能取消订阅', () => {
  vi.useFakeTimers()
  const sockets = []
  class Socket extends EventTarget {
    constructor() { super(); sockets.push(this) }
    close() { this.onclose?.() }
  }
  vi.stubGlobal('WebSocket', Socket)
  const refresh = vi.fn()
  const reload = vi.fn()
  const off = onEvent('vote', refresh)
  const stop = onReconnect(reload)
  try {
    connectWs()
    sockets[0].onopen()
    sockets[0].onmessage({ data: '{"type":"vote"}' })
    expect(refresh).toHaveBeenCalledOnce()
    expect(reload).not.toHaveBeenCalled()
    sockets[0].close()
    vi.advanceTimersByTime(1000)
    sockets[1].onopen()
    expect(reload).toHaveBeenCalledOnce()
    off()
    sockets[1].onmessage({ data: '{"type":"vote"}' })
    expect(refresh).toHaveBeenCalledOnce()
  } finally {
    off()
    stop()
  }
})

it('换账号后立即刷新未读数，旧账号的迟到响应不能覆盖新账号', async () => {
  setActivePinia(createPinia())
  const unread = useUnreadStore()
  let resolve
  vi.spyOn(api, 'get').mockReturnValueOnce(new Promise((r) => { resolve = r })).mockResolvedValue({ unread: 2 })
  const old = unread.refresh()
  unread.clear()
  await unread.refresh()
  resolve({ unread: 17 })
  await old
  expect(unread.dm).toBe(2)
})

it('退出请求失败时保留会话以便重试', async () => {
  setActivePinia(createPinia())
  const auth = useAuthStore()
  auth.setUser({ username: 'student' })
  vi.spyOn(api, 'post').mockRejectedValueOnce(new Error('断网')).mockResolvedValue({ ok: true })
  await expect(auth.logout()).rejects.toThrow('断网')
  expect(auth.isLogin).toBe(true)
  await auth.logout()
  expect(auth.isLogin).toBe(false)
})

it('刷新中连续收到多次通知，只补拉一次且采用最新计数', async () => {
  setActivePinia(createPinia())
  const unread = useUnreadStore()
  let resolve
  const get = vi.spyOn(api, 'get').mockReturnValueOnce(new Promise((r) => { resolve = r })).mockResolvedValue({ unread: 3 })
  const first = unread.refresh()
  void unread.refresh()
  void unread.refresh()
  resolve({ unread: 1 })
  await first
  expect(get).toHaveBeenCalledTimes(2)
  expect(unread.dm).toBe(3)
})
