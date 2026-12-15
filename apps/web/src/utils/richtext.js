/* 富文本净化与分行（首页「今日作业」和备忘录页共用）—— 从旧版 richtext.js 移植为 ESM。
 *
 * 白名单（和 server 端 sanitize-html 口径一致）：
 *   · 标签只放行 span / div / br，其余标签脱壳保留文字，script 之类整棵丢掉
 *   · span 上只留 color 和 background-color，值必须是安全的颜色写法
 *   · 解析用 DOMParser（惰性文档，里面的 script 不执行、img.onerror 不触发）
 */

const RT_OK_TAGS = ['span', 'div', 'br']
const RT_DROP_TAGS = ['script', 'style', 'noscript', 'template', 'iframe', 'object', 'embed', 'svg', 'math']
const RT_HEX = /^#([0-9a-f]{3}|[0-9a-f]{4}|[0-9a-f]{6}|[0-9a-f]{8})$/i
const RT_RGB = /^rgba?\([0-9.,%\s]+\)$/i
const RT_WORD = /^[a-z]{3,20}$/

export function escapeHtmlText(s) {
  return String(s == null ? '' : s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}

/* 深色主题下只带背景高亮的 span：文字继承 var(--text)（浅色），
 * 落在浅黄/浅绿底上就看不见了。这里给「有背景色但没指定字色」的 span
 * 补一个深色字，浅色主题下本来就是深字，行为不变。 */
function readableColor(style) {
  if (!style) return style
  const hasBg = /(^|;)background-color\s*:/i.test(style)
  const hasColor = /(^|;)color\s*:/i.test(style)
  return hasBg && !hasColor ? style + ';color:#1b2340' : style
}

/** style 里只留 color / background-color 两条，值必须是安全的颜色写法。 */
export function rtSafeStyle(styleStr) {
  const keep = []
  String(styleStr || '').split(';').forEach((part) => {
    const i = part.indexOf(':')
    if (i < 0) return
    const k = part.slice(0, i).trim().toLowerCase()
    const v = part.slice(i + 1).trim()
    if (k !== 'color' && k !== 'background-color') return
    if (!RT_HEX.test(v) && !RT_RGB.test(v) && !RT_WORD.test(v)) return
    keep.push(k + ':' + v)
  })
  return keep.join(';')
}

/** 按白名单重建：允许的标签建新节点，不允许的只把子节点提上来（保留文字、丢掉标签和属性）。 */
function rtClone(node, out) {
  if (!node) return
  const kids = Array.prototype.slice.call(node.childNodes || [])
  for (const n of kids) {
    if (n.nodeType === 3) {
      out.appendChild(document.createTextNode(n.nodeValue))
      continue
    }
    if (n.nodeType !== 1) continue
    const tag = String(n.tagName || '').toLowerCase()
    if (RT_DROP_TAGS.indexOf(tag) >= 0) continue
    if (RT_OK_TAGS.indexOf(tag) < 0) {
      rtClone(n, out)
      continue
    }
    const el = document.createElement(tag)
    if (tag === 'span') {
      const st = readableColor(rtSafeStyle(n.getAttribute('style')))
      if (st) el.setAttribute('style', st)
    }
    rtClone(n, el)
    out.appendChild(el)
  }
}

/** 净化：返回可以安全 v-html 的行内 HTML。 */
export function sanitizeRich(html) {
  const src = String(html == null ? '' : html)
  if (!src) return ''
  if (!/[<&]/.test(src)) return escapeHtmlText(src)
  try {
    const doc = new DOMParser().parseFromString('<body>' + src, 'text/html')
    const out = document.createElement('div')
    rtClone(doc.body, out)
    return out.innerHTML
  } catch {
    // 解析/重建出意外就退回纯文本：宁可丢颜色，也不能把没验过的 HTML 直接渲染出去
    return escapeHtmlText(src)
  }
}

/** 内容 HTML → 每行 { html, text }：「行数 = 作业条数」是打勾下标口径的根基。 */
export function rtLines(html) {
  const box = document.createElement('div')
  box.innerHTML = sanitizeRich(html)
  const rows = []
  let row = null
  const ensureRow = () => {
    if (!row) {
      row = document.createElement('div')
      rows.push(row)
    }
    return row
  }
  const endRow = () => {
    row = null
  }

  // 样式链 stack：每层 frame {style, el, parent}，el 懒创建、挂父层 span 内（保文字顺序与继承）
  let stack = []
  const ensureEl = (frame) => {
    if (frame.el) return frame.el
    const el = document.createElement('span')
    if (frame.style) el.setAttribute('style', frame.style)
    const parentEl = frame.parent ? ensureEl(frame.parent) : ensureRow()
    parentEl.appendChild(el)
    frame.el = el
    return el
  }
  const host = () => (stack.length ? ensureEl(stack[stack.length - 1]) : ensureRow())

  const walk = function (node) {
    for (const n of Array.prototype.slice.call(node.childNodes)) {
      if (n.nodeType === 3) {
        host().appendChild(document.createTextNode(n.nodeValue))
        continue
      }
      if (n.nodeType !== 1) continue
      const tag = String(n.tagName || '').toLowerCase()
      if (tag === 'br') {
        endRow()
        stack.forEach((s) => {
          s.el = null
        })
        continue
      }
      if (tag === 'div') {
        endRow()
        const saved = stack
        stack = []
        walk(n)
        stack = saved
        endRow()
        continue
      }
      const frame = {
        style: readableColor(rtSafeStyle(n.getAttribute('style'))),
        el: null,
        parent: stack.length ? stack[stack.length - 1] : null,
      }
      stack.push(frame)
      walk(n)
      stack.pop()
    }
  }
  walk(box)

  const out = []
  rows.forEach((d) => {
    const text = String(d.textContent || '').replace(/\s+/g, ' ').trim()
    if (text) out.push({ html: d.innerHTML, text })
  })
  return out
}

/** 只要纯文本行数组（计数、复制、统计口径用）。 */
export function memoTextLines(html) {
  return rtLines(html).map((l) => l.text)
}

/** 富文本 → 单行纯文本（列表预览用；不会把 <div> 当字面量显示出来）。 */
export function plainText(html) {
  return rtLines(html).map((l) => l.text).join(' ')
}
