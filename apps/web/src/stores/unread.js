// 未读悄悄话计数：30 秒轮询 + 切回前台刷新 + WS dm 事件即时刷新（App.vue 接线）。
// 契约：GET /api/messages/unread → {unread}
import { defineStore } from 'pinia'
import { api } from '../api/client'

export const useUnreadStore = defineStore('unread', {
  state: () => ({
    dm: 0,
    controller: null,
    generation: 0,
    refreshPending: false,
  }),
  actions: {
    async refresh() {
      if (this.controller) {
        this.refreshPending = true
        return
      }
      this.controller = new AbortController()
      const request = ++this.generation
      try {
        const data = await api.get('/api/messages/unread', { signal: this.controller.signal })
        if (request === this.generation) this.dm = data?.unread || 0
      } catch {
        /* 接口异常时保持原值 */
      } finally {
        if (request === this.generation) {
          this.controller = null
          // 合并请求期间收到的推送，再取一次最新值。
          if (this.refreshPending) {
            this.refreshPending = false
            void this.refresh()
          }
        }
      }
    },
    clear() {
      this.generation++
      this.controller?.abort()
      this.controller = null
      this.refreshPending = false
      this.dm = 0
    },
  },
})
