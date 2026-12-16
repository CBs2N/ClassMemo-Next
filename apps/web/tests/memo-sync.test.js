import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { api } from '../src/api/client'
import { createDoneStore } from '../src/views/memo/done.js'

vi.mock('../src/api/client', () => ({ api: { post: vi.fn(), get: vi.fn() } }))
vi.mock('../src/utils/idb', () => ({ idbGet: async () => undefined, idbSet: async () => true }))

const day = '2026-12-16'
let store
beforeEach(() => {
  vi.useFakeTimers()
  vi.resetAllMocks()
  store = createDoneStore({ getUsername: () => 'student', toast: vi.fn() })
})
afterEach(() => {
  store.dispose()
  vi.useRealTimers()
})

it('仅重试同一天未成功的科目，成功后不再重发', async () => {
  api.post.mockResolvedValueOnce({}).mockRejectedValueOnce(new Error('断网')).mockResolvedValue({})
  store.markSubjectPending(day, '语文')
  store.markSubjectPending(day, '数学')
  await store.queueFlush(day)
  expect(store.pendingCount.value).toBe(1)
  await vi.advanceTimersByTimeAsync(30000)
  expect(api.post.mock.calls.map(([, body]) => body.subject)).toEqual(['语文', '数学', '数学'])
  expect(store.pendingCount.value).toBe(0)
})

it('前一天失败的长作业勾选不能盖回次日取消的状态', async () => {
  api.post.mockRejectedValueOnce(new Error('断网')).mockResolvedValue({})
  store.done['long/42'] = true
  store.markLongPending(day, 42)
  await store.queueFlush(day)
  delete store.done['long/42']
  store.markLongPending('2026-12-17', 42)
  await store.queueFlush('2026-12-17')
  await vi.advanceTimersByTimeAsync(30000)
  expect(api.post.mock.calls.map(([, body]) => body.done)).toEqual([true, false])
  expect(store.pendingCount.value).toBe(0)
})

it('刷新时的旧响应不会覆盖请求发出后已同步的勾选', async () => {
  api.get.mockResolvedValue({ subjects: { 数学: { done: true, items: [0] } } })
  await store.loadDoneState(day)
  let resolve
  api.get.mockImplementationOnce(() => new Promise((r) => { resolve = r }))
  const request = store.loadDoneState(day)
  await Promise.resolve()
  delete store.done[`${day}/数学`]
  delete store.done[`${day}/数学/0`]
  store.markSubjectPending(day, '数学')
  await store.queueFlush(day)
  api.get.mockResolvedValue({ subjects: {} })
  resolve({ subjects: { 数学: { done: true, items: [0] } } })
  await request
  expect(store.checkedItemIndexes(day, '数学')).toEqual([])
})
