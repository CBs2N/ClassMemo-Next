import { describe, expect, it } from 'vitest'
import {
  escapeHtmlText,
  memoTextLines,
  plainText,
  rtLines,
  rtSafeStyle,
  sanitizeRich
} from '../src/utils/richtext.js'

describe('escapeHtmlText', () => {
  it('把 null / undefined 当空串', () => {
    expect(escapeHtmlText(null)).toBe('')
    expect(escapeHtmlText(undefined)).toBe('')
  })

  it('转义 & < >，其余原样', () => {
    expect(escapeHtmlText('a & b < c > d')).toBe('a &amp; b &lt; c &gt; d')
    expect(escapeHtmlText('引号 " 与 单引号 \'')).toBe('引号 " 与 单引号 \'')
  })
})

describe('rtSafeStyle', () => {
  it('只保留 color / background-color', () => {
    expect(rtSafeStyle('color:#f00;font-size:12px;background-color:rgb(1, 2, 3)')).toBe(
      'color:#f00;background-color:rgb(1, 2, 3)'
    )
  })

  it('丢弃不安全的颜色值', () => {
    expect(rtSafeStyle('color:url(javascript:alert(1))')).toBe('')
    expect(rtSafeStyle('background-color:expression(alert(1))')).toBe('')
  })

  it('空值返回空串', () => {
    expect(rtSafeStyle(undefined)).toBe('')
    expect(rtSafeStyle('color')).toBe('')
  })
})

describe('sanitizeRich', () => {
  it('纯文本原样转义返回', () => {
    expect(sanitizeRich('今天没有作业')).toBe('今天没有作业')
    expect(sanitizeRich('a < b')).toBe('a &lt; b')
  })

  it('整棵丢掉 script / style', () => {
    expect(sanitizeRich('<div>作业<script>alert(1)</script></div>')).toBe('<div>作业</div>')
    expect(sanitizeRich('<style>body{display:none}</style>作业')).toBe('作业')
  })

  it('白名单外的标签脱壳保留文字', () => {
    expect(sanitizeRich('<b>粗体</b><i>斜体</i>')).toBe('粗体斜体')
  })

  it('保留 span / div / br', () => {
    expect(sanitizeRich('<div>甲</div><div>乙<br>丙</div>')).toBe('<div>甲</div><div>乙<br>丙</div>')
  })

  it('span 上只留安全样式，其余属性丢弃', () => {
    expect(sanitizeRich('<span style="color:#f00" onclick="alert(1)">红</span>')).toBe(
      '<span style="color:#f00">红</span>'
    )
    expect(sanitizeRich('<span style="font-weight:bold">粗</span>')).toBe('<span>粗</span>')
  })

  it('只有背景色的 span 补深色字', () => {
    expect(sanitizeRich('<span style="background-color:#ff0">高亮</span>')).toBe(
      '<span style="background-color:#ff0;color:#1b2340">高亮</span>'
    )
  })

  it('空值返回空串', () => {
    expect(sanitizeRich(null)).toBe('')
    expect(sanitizeRich('')).toBe('')
  })
})

describe('rtLines', () => {
  it('按 div / br 分行，行数等于作业条数', () => {
    const rows = rtLines('<div>语文：抄写</div><div>数学：练习册</div>')
    expect(rows).toHaveLength(2)
    expect(rows.map((r) => r.text)).toEqual(['语文：抄写', '数学：练习册'])
  })

  it('br 也能分行', () => {
    expect(rtLines('第一条<br>第二条').map((r) => r.text)).toEqual(['第一条', '第二条'])
  })

  it('空行不计入', () => {
    expect(rtLines('<div>甲</div><div><br></div><div>乙</div>').map((r) => r.text)).toEqual([
      '甲',
      '乙'
    ])
  })

  it('行内样式保留在 html 里', () => {
    const [row] = rtLines('<div><span style="color:#f00">红字</span>作业</div>')
    expect(row.html).toContain('color:#f00')
    expect(row.text).toBe('红字作业')
  })

  it('script 不参与分行', () => {
    expect(rtLines('<div>作业<script>alert(1)</script></div>').map((r) => r.text)).toEqual(['作业'])
  })
})

describe('memoTextLines / plainText', () => {
  it('memoTextLines 只取纯文本行', () => {
    expect(memoTextLines('<div>甲</div><div>乙</div>')).toEqual(['甲', '乙'])
  })

  it('plainText 拼成单行，不会把 div 当字面量', () => {
    expect(plainText('<div>甲</div><div>乙</div>')).toBe('甲 乙')
  })

  it('空内容返回空数组 / 空串', () => {
    expect(memoTextLines('')).toEqual([])
    expect(plainText('')).toBe('')
  })
})
