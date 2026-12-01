export const NAV_HOME = { to: '/', icon: 'home', label: '首页' }

export const NAV_GROUPS = [
  {
    label: '学习',
    items: [
      { to: '/ai', icon: 'robot', label: 'AI' },
      { to: '/memo', icon: 'book', label: '备忘录' },
      { to: '/timetable', icon: 'calendar', label: '课表' },
      { to: '/weather', icon: 'cloud', label: '天气' },
    ],
  },
  {
    label: '班级',
    items: [
      { to: '/calendar', icon: 'grid', label: '日历' },
      { to: '/duty', icon: 'check', label: '值日' },
      { to: '/funds', icon: 'wallet', label: '班费' },
      { to: '/vote', icon: 'vote', label: '投票' },
      { to: '/activities', icon: 'flag', label: '活动' },
      { to: '/messages', icon: 'chat', label: '消息', badge: 'dm' },
      { to: '/admin', icon: 'sliders', label: '后台', show: (auth) => auth.canAccessAdmin },
    ],
  },
  {
    label: '更多',
    items: [
      { to: '/me', icon: 'user', label: '我的' },
      { to: '/download', icon: 'download', label: '下载' },
      { to: '/guide', icon: 'compass', label: '介绍' },
      { to: '/changelog', icon: 'list', label: '更新' },
    ],
  },
]
