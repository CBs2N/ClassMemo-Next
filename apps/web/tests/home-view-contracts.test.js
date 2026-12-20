import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { api } from '../src/api/client'
import {
  getDone,
  getDuty,
  getMemo,
  getTodayDate,
  invalidateHomeCache,
} from '../src/views/home/homeData'
import { mergePopupNotices, sortByLevel } from '../src/views/home/notices'

vi.mock('../src/api/client', () => ({ api: { get: vi.fn() }, withBase: (url) => url }))

beforeEach(() => {
  vi.useFakeTimers()
  vi.setSystemTime(new Date(2026, 0, 1, 12))
  api.get.mockReset()
  invalidateHomeCache()
})

afterEach(() => {
  invalidateHomeCache()
  vi.useRealTimers()
})

describe('主页跨日数据缓存', () => {
  it('并发跨日请求使用各自 /api/today 返回的日期', async () => {
    let resolveYesterday
    const yesterdayResponse = new Promise((resolve) => {
      resolveYesterday = resolve
    })
    let todayRequests = 0
    const memoRequests = []
    const doneRequests = []
    api.get.mockImplementation((path) => {
      if (path === '/api/today') {
        todayRequests++
        return todayRequests === 1 ? yesterdayResponse : Promise.resolve({ date: '2026-01-02' })
      }
      if (path.startsWith('/api/memo?date=')) memoRequests.push(path)
      if (path.startsWith('/api/homework-done?date=')) doneRequests.push(path)
      return Promise.resolve({ path })
    })

    const yesterdayMemo = getMemo()
    const yesterdayDone = getDone()
    await Promise.resolve()
    vi.setSystemTime(new Date(2026, 0, 2, 12))
    const todayMemo = getMemo()
    const todayDone = getDone()
    await Promise.all([todayMemo, todayDone])
    resolveYesterday({ date: '2026-01-01' })
    await Promise.all([yesterdayMemo, yesterdayDone])

    expect(memoRequests).toEqual([
      '/api/memo?date=2026-01-02',
      '/api/memo?date=2026-01-01',
    ])
    expect(doneRequests).toEqual([
      '/api/homework-done?date=2026-01-02',
      '/api/homework-done?date=2026-01-01',
    ])
    expect(getTodayDate()).toBe('2026-01-02')
  })

  it('值日缓存跨本地日期后会重新请求', async () => {
    api.get.mockResolvedValue({ duties: [] })
    await getDuty()
    await getDuty()
    vi.setSystemTime(new Date(2026, 0, 2, 12))
    await getDuty()

    expect(api.get.mock.calls.filter(([path]) => path === '/api/duty')).toHaveLength(2)
  })
})

describe('公告展示顺序与弹窗同步', () => {
  it('同级公告按服务端自增 ID 倒序排列', () => {
    expect(sortByLevel([
      { id: 2, level: 'normal', created_at: '2026/9/30' },
      { id: 10, level: 'normal', created_at: '2026/10/1' },
      { id: 3, level: 'urgent', created_at: '2026/9/1' },
    ]).map((item) => item.id)).toEqual([3, 10, 2])
  })

  it('更新已弹公告附件、移除失效公告并只追加新未读项', () => {
    const alreadyPopped = new Set([1])
    const result = mergePopupNotices(
      [
        { id: 1, title: '旧公告', active: true, attachments: [] },
        { id: 2, title: '已过期公告', active: true, attachments: [] },
      ],
      [
        { id: 1, title: '公告', active: true, seen: true, attachments: [{ id: 'a' }] },
        { id: 3, title: '新公告', active: true, seen: false, attachments: [] },
        { id: 2, title: '已删除公告', active: false, seen: false, attachments: [] },
      ],
      alreadyPopped,
    )

    expect(result.map((item) => item.id)).toEqual([3, 1])
    expect(result[1].attachments).toEqual([{ id: 'a' }])
    expect(alreadyPopped.has(3)).toBe(true)
  })
})

it('早上八点跨过作业切换时间后，作业与勾选使用服务端新日期，值日不变', async () => {
  vi.setSystemTime(new Date(2026, 0, 2, 7, 59))
  api.get.mockImplementation(async (path) => path === '/api/today'
    ? { date: new Date().getHours() < 8 ? '2026-01-01' : '2026-01-02' }
    : { path })
  const before = await Promise.all([getMemo(), getDone(), getDuty()])
  vi.setSystemTime(new Date(2026, 0, 2, 8))
  const after = await Promise.all([getMemo(), getDone(), getDuty()])
  expect(before[0].path).toBe('/api/memo?date=2026-01-01')
  expect(after[0].path).toBe('/api/memo?date=2026-01-02')
  expect(after[1].path).toBe('/api/homework-done?date=2026-01-02')
  expect(after[2]).toBe(before[2])
  expect(api.get.mock.calls.filter(([p]) => p === '/api/today')).toHaveLength(2)
})
