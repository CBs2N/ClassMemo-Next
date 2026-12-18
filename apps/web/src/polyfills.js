// 旧内核兜底：手表 / 旧 Android WebView / 旧 WebKit 缺少的 ES 新 API。
// 必须作为 main.js 的第一个 import：ESM 依赖按 import 顺序求值，
// 这样路由懒加载时 Vite 的预加载助手（内部无条件调用 Promise.allSettled）已经能正常工作。
/* eslint-disable no-extend-native */

// globalThis（Chrome 71 / Safari 12.1）：浏览器里全局对象就是 window
if (typeof globalThis === 'undefined') {
  window.globalThis = window
}

// Promise.allSettled（Chrome 76 / Safari 13）—— 缺它时所有路由懒加载直接抛错白屏
if (typeof Promise.allSettled !== 'function') {
  Promise.allSettled = function allSettled(iterable) {
    const list = Array.from(iterable)
    return Promise.all(
      list.map((item) =>
        Promise.resolve(item).then(
          (value) => ({ status: 'fulfilled', value }),
          (reason) => ({ status: 'rejected', reason }),
        ),
      ),
    )
  }
}

// Promise.prototype.finally（Chrome 63 / Safari 11.1）
if (typeof Promise.prototype.finally !== 'function') {
  Promise.prototype.finally = function finallyPolyfill(onFinally) {
    const P = this.constructor || Promise
    const run = typeof onFinally === 'function' ? onFinally : () => undefined
    return this.then(
      (value) =>
        P.resolve(run()).then(() => value),
      (reason) =>
        P.resolve(run()).then(() => {
          throw reason
        }),
    )
  }
}

// AbortController / AbortSignal（Chrome 66 / Safari 12.1）：
// 只实现页面用到的 signal / abort / addEventListener 子集；
// 老浏览器的 fetch 不认识 signal 选项会忽略它，超时回调照常触发 abort() 不报错。
if (typeof window.AbortController !== 'function') {
  const createSignal = () => {
    const listeners = []
    const signal = {
      aborted: false,
      reason: undefined,
      onabort: null,
      addEventListener(type, fn) {
        if (type === 'abort' && typeof fn === 'function' && listeners.indexOf(fn) < 0) listeners.push(fn)
      },
      removeEventListener(type, fn) {
        const i = listeners.indexOf(fn)
        if (i >= 0) listeners.splice(i, 1)
      },
      dispatchEvent(evt) {
        const event = evt || { type: 'abort', target: signal }
        if (typeof signal.onabort === 'function') signal.onabort(event)
        listeners.slice().forEach((fn) => {
          try {
            fn.call(signal, event)
          } catch {
            /* 监听器自身异常不影响 abort */
          }
        })
        return true
      },
    }
    return signal
  }
  window.AbortController = function AbortController() {
    const signal = createSignal()
    this.signal = signal
    this.abort = function abort(reason) {
      if (signal.aborted) return
      signal.aborted = true
      signal.reason = reason
      signal.dispatchEvent({ type: 'abort', target: signal })
    }
  }
}

// MediaQueryList.addEventListener（Safari 14 之前只有 addListener）
if (
  typeof window.MediaQueryList !== 'undefined' &&
  window.MediaQueryList.prototype &&
  typeof window.MediaQueryList.prototype.addEventListener !== 'function'
) {
  const proto = window.MediaQueryList.prototype
  proto.addEventListener = function addEventListener(type, fn) {
    if (type === 'change' && typeof fn === 'function' && typeof this.addListener === 'function') this.addListener(fn)
  }
  proto.removeEventListener = function removeEventListener(type, fn) {
    if (type === 'change' && typeof fn === 'function' && typeof this.removeListener === 'function') {
      this.removeListener(fn)
    }
  }
}

// Object.fromEntries（Chrome 73 / Safari 12.1）
if (typeof Object.fromEntries !== 'function') {
  Object.fromEntries = function fromEntries(entries) {
    const out = {}
    const list = Array.from(entries)
    for (let i = 0; i < list.length; i++) out[list[i][0]] = list[i][1]
    return out
  }
}

// Object.hasOwn（Chrome 93 / Safari 15.4）
if (typeof Object.hasOwn !== 'function') {
  Object.hasOwn = function hasOwn(obj, key) {
    return Object.prototype.hasOwnProperty.call(obj, key)
  }
}

// Array.prototype.flat / flatMap（Chrome 69 / Safari 12）
if (typeof Array.prototype.flat !== 'function') {
  Array.prototype.flat = function flat(depth) {
    const limit = depth === undefined ? 1 : Number(depth)
    const out = []
    const walk = (arr, level) => {
      for (let i = 0; i < arr.length; i++) {
        const v = arr[i]
        if (Array.isArray(v) && level > 0) walk(v, level - 1)
        else out.push(v)
      }
    }
    walk(this, limit)
    return out
  }
}
if (typeof Array.prototype.flatMap !== 'function') {
  Array.prototype.flatMap = function flatMap(callback, thisArg) {
    return this.map(callback, thisArg).flat()
  }
}

// Array.prototype.at（Chrome 92 / Safari 15.4）
if (typeof Array.prototype.at !== 'function') {
  Array.prototype.at = function at(index) {
    const len = this.length >>> 0
    const n = Math.trunc(Number(index)) || 0
    const k = n < 0 ? len + n : n
    return k < 0 || k >= len ? undefined : this[k]
  }
}

// String.prototype.replaceAll（Chrome 85 / Safari 13.1）
if (typeof String.prototype.replaceAll !== 'function') {
  String.prototype.replaceAll = function replaceAll(search, replacement) {
    if (search instanceof RegExp) {
      if (!search.global) throw new TypeError('replaceAll must be called with a global RegExp')
      return this.replace(search, replacement)
    }
    const from = String(search)
    if (typeof replacement === 'function') {
      return this.replace(new RegExp(from.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'), 'g'), replacement)
    }
    return this.split(from).join(String(replacement))
  }
}

// queueMicrotask（Chrome 71 / Safari 12.1）
if (typeof window.queueMicrotask !== 'function') {
  window.queueMicrotask = function queueMicrotask(callback) {
    Promise.resolve().then(callback).catch((err) => {
      setTimeout(() => {
        throw err
      }, 0)
    })
  }
}

// requestIdleCallback / cancelIdleCallback（Safari 16 之前没有）
if (typeof window.requestIdleCallback !== 'function') {
  window.requestIdleCallback = function requestIdleCallback(callback) {
    const start = Date.now()
    return setTimeout(() => {
      callback({
        didTimeout: false,
        timeRemaining: () => Math.max(0, 50 - (Date.now() - start)),
      })
    }, 1)
  }
  window.cancelIdleCallback = function cancelIdleCallback(id) {
    clearTimeout(id)
  }
}

// ResizeObserver（Chrome 64 / Safari 13.1）：仅桌面悬浮窗用到，缺失时给空实现避免构造报错
if (typeof window.ResizeObserver !== 'function') {
  window.ResizeObserver = function ResizeObserver() {
    this.observe = function observe() {}
    this.unobserve = function unobserve() {}
    this.disconnect = function disconnect() {}
  }
}

// flex gap（Chrome 84 / Safari 14.1）：旧内核不支持时给 <html> 加 no-flex-gap 标记，
// 由 watch.css 第 18 节用相邻兄弟 margin 回退间距；否则按钮、页签会贴在一起像重叠。
;(function detectFlexGap() {
  try {
    const probe = document.createElement('div')
    probe.style.cssText = 'position:absolute;visibility:hidden;display:flex;flex-direction:column;row-gap:1px'
    probe.appendChild(document.createElement('div'))
    probe.appendChild(document.createElement('div'))
    const root = document.documentElement
    root.appendChild(probe)
    const supported = probe.scrollHeight === 1
    root.removeChild(probe)
    if (!supported) root.classList.add('no-flex-gap')
  } catch (err) {
    // 探测失败按不支持处理
    try {
      document.documentElement.classList.add('no-flex-gap')
    } catch (err2) {
      /* 忽略 */
    }
  }
})()

// Element.prototype.replaceChildren（Chrome 86 / Safari 14）
if (typeof Element !== 'undefined' && typeof Element.prototype.replaceChildren !== 'function') {
  Element.prototype.replaceChildren = function replaceChildren() {
    while (this.firstChild) this.removeChild(this.firstChild)
    for (let i = 0; i < arguments.length; i++) {
      const node = arguments[i]
      this.appendChild(typeof node === 'string' ? document.createTextNode(node) : node)
    }
  }
}
