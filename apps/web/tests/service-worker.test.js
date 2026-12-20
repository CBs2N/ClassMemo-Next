import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'
import { expect, it, vi } from 'vitest'

function worker(caches) {
  const events = {}
  const scope = 'https://school.example/v3/'
  const fetch = vi.fn().mockResolvedValue({ ok: true, type: 'basic', clone: () => ({}) })
  const self = {
    registration: { scope },
    location: new URL(scope),
    addEventListener(name, fn) { events[name] = fn },
  }
  runInNewContext(readFileSync('public/sw.js', 'utf8'), { self, caches, fetch, URL })
  function request(path, mode = 'cors') {
    let response
    events.fetch({
      request: { url: scope + path, method: 'GET', mode },
      respondWith(value) { response = value },
      waitUntil() {},
    })
    return response
  }
  return { request, fetch }
}

it('缓存存储不可用时，静态资源和页面仍能通过网络打开', async () => {
  const { request, fetch } = worker({ open: async () => { throw new Error('denied') } })
  await expect(request('assets/test.js')).resolves.toMatchObject({ ok: true })
  await expect(request('memo', 'navigate')).resolves.toMatchObject({ ok: true })
  expect(fetch).toHaveBeenCalledTimes(2)
})

it('静态缓存读取异常时继续访问网络，接口和安装包保持直连', async () => {
  const { request, fetch } = worker({ open: async () => ({ match: async () => { throw new Error('denied') } }) })
  await expect(request('assets/a.css')).resolves.toMatchObject({ ok: true })
  expect(request('api/upload/a.png')).toBeUndefined()
  expect(request('downloads/a.js')).toBeUndefined()
  expect(fetch).toHaveBeenCalledOnce()
})

it('离线导航允许回退主站外壳，课表浮窗不可误载主站', async () => {
  const cache = { match: async (key) => key === 'https://school.example/v3/' ? 'shell' : undefined }
  const { request, fetch } = worker({ open: async () => cache })
  fetch.mockRejectedValue(new Error('offline'))
  await expect(request('memo', 'navigate')).resolves.toBe('shell')
  await expect(request('float.html', 'navigate')).rejects.toThrow('offline')
})
