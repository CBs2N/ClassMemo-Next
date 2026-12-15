// 未读悄悄话计数：30 秒轮询 + 切回前台刷新 + WS dm 事件即时刷新（App.vue 接线）。
// 契约：GET /api/messages/unread → {unread}
import { defineStore } from 'pinia'
import { api } from '../api/client'

let inFlight = false
let generation = 0

export const useUnreadStore = defineStore('unread', {
  state: () => ({
    dm: 0,
  }),
  actions: {
    async refresh() {
      if (inFlight) return
      inFlight = true
      const request = ++generation
      try {
        const data = await api.get('/api/messages/unread')
        if (request === generation) this.dm = data?.unread || 0
      } catch {
        /* 接口异常时保持原值 */
      } finally {
        inFlight = false
      }
    },
    clear() {
      this.dm = 0
    },
  },
})
