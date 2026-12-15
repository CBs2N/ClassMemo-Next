// WebSocket 广播客户端：连 /ws，收到 JSON {type, ...} 后按 type 分发给订阅者。
// 页面在 onMounted 里 onWs(type, fn)，onUnmounted 时自动用返回的取消函数。
import { BASE } from './api/client'

let socket = null
let retryTimer = null
let heartbeatTimer = null
let pongTimer = null
let retryDelay = 1000
let hadOpen = false // 是否曾经连上过（重连成功才触发补拉，首连不触发）
const handlers = new Map() // type -> Set<fn>
const reconnectHandlers = new Set()

function dispatch(msg) {
  const set = handlers.get(msg.type)
  if (!set) return
  // 取快照再遍历：回调里取消订阅/订阅新回调都不会影响本次分发
  for (const fn of [...set]) {
    try { fn(msg) } catch (e) { console.error('[ws]', e) }
  }
}

function clearHeartbeat(expected = null) {
  if (expected && socket && socket !== expected) return
  clearInterval(heartbeatTimer)
  clearTimeout(pongTimer)
  heartbeatTimer = null
  pongTimer = null
}

function startHeartbeat(ws) {
  clearHeartbeat(ws)
  let lastPong = Date.now()
  const alive = () => {
    if (socket !== ws) return
    lastPong = Date.now()
    clearTimeout(pongTimer)
    pongTimer = setTimeout(() => {
      if (socket === ws) ws.close()
    }, 45000)
  }
  ws.addEventListener('message', alive)
  ws.addEventListener('close', () => clearHeartbeat(ws), { once: true })
  alive()
  heartbeatTimer = setInterval(() => {
    if (socket !== ws) return
    if (ws.readyState !== WebSocket.OPEN || Date.now() - lastPong >= 45000) {
      ws.close()
      return
    }
    ws.send(JSON.stringify({ type: 'ping' }))
  }, 25000)
}

export function connectWs() {
  if (socket) return
  const proto = location.protocol === 'https:' ? 'wss' : 'ws'
  const current = new WebSocket(`${proto}://${location.host}${BASE}/ws`)
  socket = current
  current.onopen = () => {
    if (socket !== current) return
    retryDelay = 1000
    startHeartbeat(current)
    if (hadOpen) for (const fn of reconnectHandlers) {
      try { fn() } catch (e) { console.error('[ws-reconnect]', e) }
    }
    hadOpen = true
  }
  current.onmessage = (ev) => {
    if (socket !== current) return
    try { dispatch(JSON.parse(ev.data)) } catch { /* 非 JSON 忽略 */ }
  }
  current.onclose = () => {
    if (socket !== current) return
    socket = null
    clearHeartbeat(current)
    // 指数退避重连，上限 15 秒
    clearTimeout(retryTimer)
    retryTimer = setTimeout(connectWs, retryDelay)
    retryDelay = Math.min(retryDelay * 2, 15000)
  }
  current.onerror = () => current.close()
}

export function disconnectWs() {
  clearTimeout(retryTimer)
  hadOpen = false
  if (socket) {
    const current = socket
    socket = null
    current.onclose = null
    clearHeartbeat(current)
    current.close()
  }
}

/** 断线重连成功后的补拉钩子（与旧版 connectSync 的 onReconnect 同语义），返回取消函数 */
export function onWsReconnect(fn) {
  reconnectHandlers.add(fn)
  return () => reconnectHandlers.delete(fn)
}

/** 订阅广播事件，返回取消函数 */
export function onWs(type, fn) {
  if (!handlers.has(type)) handlers.set(type, new Set())
  handlers.get(type).add(fn)
  return () => handlers.get(type)?.delete(fn)
}
