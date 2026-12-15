// 路由表：一条路由 = 一个页面，全部平铺，不做嵌套路由。
// 页面清单与旧版 22 个 HTML 一一对应（见 docs/frontend-inventory.md）；
// wall.html / intro.html 是历史外链的跳转壳，保留重定向。
import { createRouter, createWebHistory } from 'vue-router'
import { useAuthStore } from '../stores/auth'

const routes = [
  { path: '/login', name: 'login', component: () => import('../views/LoginView.vue'), meta: { public: true, title: '登录' } },

  { path: '/', name: 'home', component: () => import('../views/HomeView.vue'), meta: { title: '首页' } },
  { path: '/memo', name: 'memo', component: () => import('../legacy/MemoView-OfrlZ9Jz.js').then(module => module.default), meta: { title: '备忘录' } },
  { path: '/timetable', name: 'timetable', component: () => import('../legacy/TimetableView-CcWpkOu7.js').then(module => module.default), meta: { title: '课表' } },
  { path: '/weather', name: 'weather', component: () => import('../legacy/WeatherView-DVnL5tp6.js').then(module => module.default), meta: { title: '天气' } },
  { path: '/ai', name: 'ai', component: () => import('../legacy/AiView-BNouNQXS.js').then(module => module.default), meta: { title: 'AI' } },
  { path: '/dino', name: 'dino', component: () => import('../views/DinoView.vue'), meta: { title: 'Entertainment' } },

  { path: '/calendar', name: 'calendar', component: () => import('../legacy/CalendarView-BcjThOj-.js').then(module => module.default), meta: { title: '日历' } },
  { path: '/duty', name: 'duty', component: () => import('../legacy/DutyView-BdKEXucQ.js').then(module => module.default), meta: { title: '值日' } },
  { path: '/funds', name: 'funds', component: () => import('../legacy/FundsView-BZ1dWclv.js').then(module => module.default), meta: { title: '班费' } },
  { path: '/vote', name: 'vote', component: () => import('../legacy/VoteView-CF2lzT9p.js').then(module => module.default), meta: { title: '投票' } },
  { path: '/activities', name: 'activities', component: () => import('../legacy/ActivitiesView-CahepZfb.js').then(module => module.default), meta: { title: '活动' } },
  { path: '/messages', name: 'messages', component: () => import('../legacy/MessagesView-iWkZ_vU1.js').then(module => module.default), meta: { title: '消息' } },
  { path: '/admin', name: 'admin', component: () => import('../legacy/AdminView--qWGfZWL.js').then(module => module.default), meta: { title: '后台', manager: true } },

  { path: '/me', name: 'me', component: () => import('../legacy/MeView-bXoDQp3F.js').then(module => module.default), meta: { title: '我的' } },
  { path: '/download', name: 'download', component: () => import('../legacy/DownloadView-DRBS4Xy3.js').then(module => module.default), meta: { title: '下载' } },
  { path: '/guide', name: 'guide', component: () => import('../legacy/GuideView-CKTJIiCT.js').then(module => module.default), meta: { title: '介绍' } },
  { path: '/changelog', name: 'changelog', component: () => import('../legacy/ChangelogView-S2jyxDPr.js').then(module => module.default), meta: { title: '更新' } },

  // 不在导航里的页面（页脚 / 其它页内入口）
  { path: '/finance', name: 'finance', component: () => import('../legacy/FinanceView-B1TnWy5u.js').then(module => module.default), meta: { title: '收支' } },
  { path: '/stats', name: 'stats', component: () => import('../legacy/StatsView-DCf4c1Al.js').then(module => module.default), meta: { title: '统计' } },

  // 历史链接兼容
  { path: '/wall', redirect: { path: '/messages', hash: '#wall' } },
  { path: '/intro', redirect: { name: 'guide' } },

  { path: '/:pathMatch(.*)*', redirect: '/' },
]

// BASE_URL 由构建参数决定：根路径部署为 '/'，挂在 /v3/ 子路径时为 '/v3/'。
const router = createRouter({ history: createWebHistory(import.meta.env.BASE_URL), routes })

/**
 * 回跳地址安全校验：只接受站内绝对路径。
 * 拒绝 //evil.com、https://evil.com、javascript: 之类，避免登录后被带去外站。
 */
export function safeRedirect(raw) {
  const s = Array.isArray(raw) ? raw[0] : raw
  const p = typeof s === 'string' ? s : ''
  if (!p.startsWith('/') || p.startsWith('//') || p.includes('://')) return '/'
  return p
}

// 守卫逻辑与后端登录门禁一一对应：未登录 → /login（带回跳），非管理员 → 首页。
// 首次登录（firstLogin）必须停留在 /login 完成选职位 + 设密码。
router.beforeEach(async (to) => {
  const auth = useAuthStore()
  if (!auth.ready) await auth.fetchMe()

  if (to.meta.public) {
    if (auth.isLogin && !auth.user.firstLogin && to.name === 'login') return { name: 'home' }
    return true
  }
  if (!auth.isLogin) return { name: 'login', query: { redirect: safeRedirect(to.fullPath) } }
  if (auth.user.firstLogin) return { name: 'login' }
  if (to.meta.manager && !auth.canAccessAdmin) return { name: 'home' }
  return true
})

export default router
