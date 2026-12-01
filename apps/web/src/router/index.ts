import {
  createRouter,
  createWebHistory,
  type RouteRecordRaw,
  type NavigationGuardNext,
} from 'vue-router';
import { useAuthStore } from '@stores/auth';

const routes: RouteRecordRaw[] = [
  {
    path: '/',
    name: 'Home',
    component: () => import('@pages/Home/HomeView.vue'),
    meta: { title: '班级门户', requiresAuth: true },
  },
  {
    path: '/login',
    name: 'Login',
    component: () => import('@pages/Auth/LoginView.vue'),
    meta: { title: '登录', layout: 'auth', guestOnly: true },
  },
  {
    path: '/timetable',
    name: 'Timetable',
    component: () => import('@pages/Timetable/TimetableView.vue'),
    meta: { title: '课程表', requiresAuth: true },
  },
  {
    path: '/memo',
    name: 'Memo',
    component: () => import('@pages/Memo/MemoView.vue'),
    meta: { title: '备忘录', requiresAuth: true },
  },
  {
    path: '/messages',
    name: 'Messages',
    component: () => import('@pages/Messages/MessagesView.vue'),
    meta: { title: '消息中心', requiresAuth: true },
  },
  {
    path: '/ai',
    name: 'AI',
    component: () => import('@pages/AI/AIView.vue'),
    meta: { title: 'AI 助手', requiresAuth: true },
  },
  {
    path: '/calendar',
    name: 'Calendar',
    component: () => import('@pages/Calendar/CalendarView.vue'),
    meta: { title: '班级日历', requiresAuth: true },
  },
  {
    path: '/duty',
    name: 'Duty',
    component: () => import('@pages/Duty/DutyView.vue'),
    meta: { title: '值日表', requiresAuth: true },
  },
  {
    path: '/funds',
    name: 'Funds',
    component: () => import('@pages/Funds/FundsView.vue'),
    meta: { title: '班费使用情况', requiresAuth: true },
  },
  {
    path: '/vote',
    name: 'Vote',
    component: () => import('@pages/Vote/VoteView.vue'),
    meta: { title: '班级投票', requiresAuth: true },
  },
  {
    path: '/activities',
    name: 'Activities',
    component: () => import('@pages/Activities/ActivitiesView.vue'),
    meta: { title: '活动接龙', requiresAuth: true },
  },
  {
    path: '/me',
    name: 'Me',
    component: () => import('@pages/Me/MeView.vue'),
    meta: { title: '我的', requiresAuth: true },
  },
  {
    path: '/admin',
    name: 'Admin',
    component: () => import('@pages/Admin/AdminView.vue'),
    meta: { title: '后台管理', requiresAuth: true, requiresAdmin: true },
  },
  {
    path: '/stats',
    name: 'Stats',
    component: () => import('@pages/Stats/StatsView.vue'),
    meta: { title: '统计', requiresAuth: true },
  },
  {
    path: '/weather',
    name: 'Weather',
    component: () => import('@pages/Weather/WeatherView.vue'),
    meta: { title: '天气', requiresAuth: true },
  },
  {
    path: '/guide',
    name: 'Guide',
    component: () => import('@pages/Guide/GuideView.vue'),
    meta: { title: '使用说明', requiresAuth: false },
  },
  {
    path: '/changelog',
    name: 'Changelog',
    component: () => import('@pages/Changelog/ChangelogView.vue'),
    meta: { title: '更新日志', requiresAuth: false },
  },
  {
    path: '/download',
    name: 'Download',
    component: () => import('@pages/Download/DownloadView.vue'),
    meta: { title: '桌面版下载', requiresAuth: false },
  },
  {
    path: '/support',
    name: 'Support',
    component: () => import('@pages/Support/SupportView.vue'),
    meta: { title: '技术支持', requiresAuth: false },
  },
  {
    path: '/:pathMatch(.*)*',
    redirect: '/',
  },
];

const router = createRouter({
  history: createWebHistory(import.meta.env.BASE_URL),
  routes,
  scrollBehavior(_to, _from, savedPosition) {
    if (savedPosition) return savedPosition;
    return { top: 0 };
  },
});

router.beforeEach(async (to, _from, next: NavigationGuardNext) => {
  const authStore = useAuthStore();

  if (localStorage.getItem('access_token') && !authStore.isLoggedIn) {
    await authStore.init();
  }

  document.title = `${to.meta.title || '班级门户'} - 班级门户`;

  if (to.meta.requiresAuth && !authStore.isLoggedIn) {
    next({ name: 'Login', query: { redirect: to.fullPath } });
    return;
  }

  if (to.meta.guestOnly && authStore.isLoggedIn) {
    next({ name: 'Home' });
    return;
  }

  if (to.meta.requiresAdmin && (authStore.user?.roleLevel ?? 0) < 2) {
    next({ name: 'Home' });
    return;
  }

  next();
});

export default router;
