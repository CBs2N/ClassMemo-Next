// 备忘录富文本辅助：卡片预览截断、编辑态卡片解析/压平、带进度的附件上传。
// 口径与旧版 app.js 完全一致（「行数=条数」的根基在 utils/richtext.js，这里只做展示与编辑转换）。
import { rtLines, escapeHtmlText } from '../../utils/richtext'
import { withBase } from '../../api/client'

/** 按「可见字数」截断（标签不占字数）：数够了就把剩下的连标签一起丢掉，末尾补省略号 */
export function rtTruncate(root, n) {
  let left = n
  let over = false
  function walk(node) {
    let out = ''
    for (const c of Array.prototype.slice.call(node.childNodes)) {
      if (over || left <= 0) break // 字数已用尽：别再补一个省略号/空 span
      if (c.nodeType === 3) {
        const t = String(c.nodeValue || '')
        if (t.length <= left) {
          out += escapeHtmlText(t)
          left -= t.length
          continue
        }
        out += escapeHtmlText(t.slice(0, left)) + '…'
        left = 0
        over = true
        continue
      }
      if (c.nodeType !== 1) continue
      if (c.tagName === 'SPAN') {
        const st = c.getAttribute('style')
        const inner = walk(c)
        out += st ? `<span style="${st.replace(/"/g, '&quot;')}">${inner}</span>` : inner
      } else {
        out += walk(c)
      }
    }
    return out
  }
  return walk(root)
}

/** 卡片预览：多行合并为一行（「；」分隔），超 60 字截断，颜色/高亮保留 */
export function stripPreview(html) {
  const lines = rtLines(html)
  if (!lines.length) return ''
  const box = document.createElement('div')
  box.innerHTML = lines.map((l) => l.html).join('；') // 已净化，拼接安全
  return rtTruncate(box, 60)
}

export function textOfHtml(html) {
  const tmp = document.createElement('div')
  tmp.innerHTML = String(html || '')
  return tmp.textContent || ''
}

export function hasText(html) {
  return textOfHtml(html).replace(/[\s\u3000]/g, '') !== ''
}

/** 单行按序号拆分为多项：含序号 → 拆开（该行降级为纯文本）；无序号 → 保留原 HTML */
export function splitLineBySerial(line) {
  const text = textOfHtml(line)
  const re = /(?:^|[\s(（])(\d{1,2})[.、）)．](?!\d)/g
  const marks = []
  let m
  while ((m = re.exec(text))) marks.push({ start: m.index, end: re.lastIndex })
  if (!marks.length) return [line.trim()]
  if (marks.length === 1) {
    if (marks[0].start === 0) return [escapeHtmlText(text.slice(marks[0].end).trim())]
    return [line.trim()]
  }
  const parts = []
  const prefix = text.slice(0, marks[0].start).trim()
  for (let i = 0; i < marks.length; i++) {
    const s = marks[i].end
    const e = i + 1 < marks.length ? marks[i + 1].start : text.length
    const seg = text.slice(s, e).trim()
    if (seg) parts.push(escapeHtmlText(i === 0 && prefix ? prefix + ' ' + seg : seg))
  }
  return parts.length ? parts : [line.trim()]
}

/** 已存内容 → 编辑卡片数组：先按行（br/div）拆，单行再按序号拆 */
export function parseItems(html) {
  const norm = String(html || '')
    .replace(/<br\s*\/?>/gi, '\n')
    .replace(/<div[^>]*>/gi, '\n')
    .replace(/<\/div>/gi, '')
  const lines = norm
    .split('\n')
    .map((s) => s.trim())
    .filter(hasText)
  const items = []
  for (const line of lines) items.push(...splitLineBySerial(line))
  return items.filter(hasText)
}

/** 单项内容压平为一行（卡片=一行，便于统计） */
export function flattenItem(html) {
  return String(html || '')
    .replace(/<br\s*\/?>/gi, ' ')
    .replace(/<div[^>]*>/gi, ' ')
    .replace(/<\/div>/gi, '')
    .replace(/&nbsp;/gi, ' ')
    .replace(/\u3000/g, ' ')
}

/**
 * FormData 上传带进度（api() 客户端不带 progress 事件，这里用 XHR 直连）。
 * options: { signal?: AbortSignal, timeout?: number }，timeout 默认 10 分钟，传 0 可关闭。
 * 返回 Promise 并额外挂载 abort()，兼容原有 await 用法，也允许直接取消当前请求。
 */
export function uploadWithProgress(url, fd, onProgress, options = {}) {
  const signal = options.signal
  const timeout = options.timeout === undefined ? 10 * 60 * 1000 : Math.max(0, Number(options.timeout) || 0)
  let cancel = () => {}

  const promise = new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest()
    let timer = null
    let settled = false

    const cleanup = () => {
      if (timer !== null) clearTimeout(timer)
      timer = null
      if (signal) signal.removeEventListener('abort', onAbort)
    }
    const fail = (err, abortRequest = true) => {
      if (settled) return
      settled = true
      cleanup()
      if (abortRequest) xhr.abort()
      reject(err)
    }
    const onAbort = () => {
      const err = new Error('上传已取消')
      err.name = 'AbortError'
      fail(err)
    }
    const progress = (percent) => {
      try {
        if (onProgress) onProgress(percent)
      } catch {
        /* 进度回调出错不能把上传Promise 悬挂住 */
      }
    }
    cancel = onAbort

    xhr.open('POST', withBase(url))
    xhr.withCredentials = true
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable) progress(Math.round((e.loaded / e.total) * 100))
    }
    xhr.onload = () => {
      if (settled) return
      let data = null
      try {
        data = JSON.parse(xhr.responseText)
      } catch {
        /* 非 JSON 响应按空处理 */
      }
      if (xhr.status < 200 || xhr.status >= 300 || data?.ok !== true || !data.attachment?.id) {
        fail(new Error(data?.error || `未收到附件保存确认（${xhr.status}），请刷新后检查`), false)
        return
      }
      // upload 事件可能停在 99%，成功响应前必须补齐 100%。
      progress(100)
      settled = true
      cleanup()
      resolve(data)
    }
    xhr.onerror = () => fail(new Error('网络错误，请检查连接后重试'))
    xhr.onabort = onAbort
    xhr.ontimeout = () => {
      const err = new Error(`上传超时（${Math.ceil(timeout / 1000)} 秒），请重试`)
      err.name = 'TimeoutError'
      fail(err)
    }

    if (signal) {
      if (signal.aborted) {
        onAbort()
        return
      }
      signal.addEventListener('abort', onAbort, { once: true })
    }
    if (timeout > 0) {
      timer = setTimeout(() => {
        const err = new Error(`上传超时（${Math.ceil(timeout / 1000)} 秒），请重试`)
        err.name = 'TimeoutError'
        fail(err)
      }, timeout)
    }
    try {
      xhr.send(fd)
    } catch (err) {
      fail(err instanceof Error ? err : new Error('上传请求发送失败'), false)
    }
  })

  promise.abort = () => cancel()
  return promise
}

/** 复制纯文本：clipboard API + execCommand 兜底（旧版口径） */
export async function copyText(text) {
  if (navigator.clipboard && navigator.clipboard.writeText) {
    try {
      await navigator.clipboard.writeText(text)
      return true
    } catch {
      /* 落到兜底 */
    }
  }
  try {
    const ta = document.createElement('textarea')
    ta.value = text
    ta.style.position = 'fixed'
    ta.style.opacity = '0'
    document.body.appendChild(ta)
    ta.select()
    document.execCommand('copy')
    document.body.removeChild(ta)
    return true
  } catch {
    return false
  }
}
