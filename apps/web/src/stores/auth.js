// 登录态：全站唯一来源。/api/me 未登录返回 {user:null}，不报 401。
import { defineStore } from 'pinia'
import { api } from '../api/client'

export const useAuthStore = defineStore('auth', {
  state: () => ({
    user: null, // pubUser 形状：{id, username, displayName, roleLevel, position, position2, perms, ...}
    ready: false, // 是否已完成首次 /api/me
  }),
  getters: {
    isLogin: (s) => !!s.user,
    level: (s) => s.user?.roleLevel || 0,
    perms: (s) => s.user?.perms || [],
    isAdmin: (s) => (s.user?.roleLevel || 0) >= 1,
    isSuper: (s) => (s.user?.roleLevel || 0) >= 2,
    /** 电教委员判定与后端 requireElecAdmin 同口径：按职位而非等级 */
    isElecAdmin: (s) => {
      const u = s.user
      if (!u) return false
      return [u.position, u.position2].includes('电教委员')
    },
    hasPosition: (s) => (p) => {
      const u = s.user
      return !!u && [u.position, u.position2].includes(p)
    },
    /**
     * 后台入口权限：**只有超管（班主任 / 电教委员）能进后台管理**。
     * 普通用户和课代表/班长这类管理员一律看不到入口、直接访问也会被路由守卫送回首页
     * （与后端 RequireLevel<2> 同口径）。
     */
    canAccessAdmin: (s) =>
      (s.user?.roleLevel || 0) >= 2 || [s.user?.position, s.user?.position2].includes('电教委员'),
  },
  actions: {
    async fetchMe() {
      try {
        const data = await api.get('/api/me')
        this.user = data?.user || null
      } catch {
        this.user = null
      } finally {
        this.ready = true
      }
    },
    async login(username, password) {
      const data = await api.post('/api/login', { username, password })
      this.user = data.user || null
      if (!this.user) {
        // 兜底：登录成功后立刻补一次 me
        await this.fetchMe()
      }
      return this.user
    },
    async logout() {
      const result = await api.post('/api/logout')
      if (result?.ok !== true) throw new Error('未收到退出确认，请重试')
      this.user = null
    },
    setUser(u) {
      this.user = u
    },
  },
})
