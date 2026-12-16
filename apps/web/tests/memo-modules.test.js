import { describe, expect, it } from 'vitest'
import { subjectIcon, fmtCnDate, shiftDateStr } from '../src/views/memo/subjects.js'
import { createDoneStore } from '../src/views/memo/done.js'
import OverridePanel from '../src/views/memo/OverridePanel.vue'
import CongratsOverlay from '../src/views/memo/CongratsOverlay.vue'
import ThemeSwitcher from '../src/components/ThemeSwitcher.vue'
import AvatarUploader from '../src/components/AvatarUploader.vue'

// 这批模块以前是缺的（views/ 下引用了不存在的文件），补齐后先保证「能被解析」。
describe('缺失模块补齐', () => {
  it('组件与模块都能正常加载', () => {
    expect(OverridePanel).toBeTruthy()
    expect(CongratsOverlay).toBeTruthy()
    expect(ThemeSwitcher).toBeTruthy()
    expect(AvatarUploader).toBeTruthy()
    expect(typeof createDoneStore).toBe('function')
  })
})

describe('学科图标与日期工具', () => {
  it('认识的学科给对应图标', () => {
    expect(subjectIcon('语文')).toBe('📖')
    expect(subjectIcon('数学')).toBe('📐')
  })

  it('不认识的学科用 📌', () => {
    expect(subjectIcon('音乐')).toBe('📌')
    expect(subjectIcon('')).toBe('📌')
  })

  it('日期按本地时区解析，不会差一天', () => {
    // new Date('YYYY-MM-DD') 是按 UTC 解析的，负时区会差一天
    expect(fmtCnDate('2026-12-15').startsWith('2026年12月15日')).toBe(true)
    const week = ['日', '一', '二', '三', '四', '五', '六'][new Date('2026-12-15T00:00:00').getDay()]
    expect(fmtCnDate('2026-12-15')).toContain(`周${week}`)
  })

  it('解析不了就原样返回', () => {
    expect(fmtCnDate('不是日期')).toBe('不是日期')
  })

  it('加减天数跨月跨年都对', () => {
    expect(shiftDateStr('2026-12-31', 1)).toBe('2027-01-01')
    expect(shiftDateStr('2027-01-01', -1)).toBe('2026-12-31')
    expect(shiftDateStr('2026-03-01', -1)).toBe('2026-02-28')
    expect(shiftDateStr('2024-03-01', -1)).toBe('2024-02-29') // 闰年
    expect(shiftDateStr('2026-12-15', 0)).toBe('2026-12-15')
  })
})

describe('打勾仓库', () => {
  it('接口齐全，勾选下标按升序取', () => {
    const store = createDoneStore({ getUsername: () => 'stu01', toast: () => {} })
    expect(store.done).toBeTruthy()
    expect(store.pending).toBeTruthy()
    expect(store.pendingCount.value).toBe(0)
    store.done['2026-12-15/语文'] = true
    store.done['2026-12-15/语文/1'] = true
    store.done['2026-12-15/语文/0'] = true
    store.done['2026-12-15/数学/0'] = true
    expect(store.checkedItemIndexes('2026-12-15', '语文')).toEqual([0, 1])
    expect(store.checkedItemIndexes('2026-12-15', '数学')).toEqual([0])
    expect(store.checkedItemIndexes('2026-12-16', '语文')).toEqual([])
  })
})
