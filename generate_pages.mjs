import { writeFileSync } from 'fs'

const pages = [
  { dir: 'Timetable', name: 'TimetableView', title: '课程表', icon: '🗓️', desc: '今日/全周课表、编辑课表、换课调课、假期规则' },
  { dir: 'Memo', name: 'MemoView', title: '备忘录', icon: '📝', desc: '学科作业卡片、富文本编辑、附件、长作业、历史记录' },
  { dir: 'Messages', name: 'MessagesView', title: '消息中心', icon: '💬', desc: '留言墙、悄悄话、好友、匿名、举报、导出导入' },
  { dir: 'AI', name: 'AIView', title: 'AI 助手', icon: '🤖', desc: '智能聊天、上下文感知、多模型支持' },
  { dir: 'Calendar', name: 'CalendarView', title: '班级日历', icon: '📅', desc: '月/周视图、事件管理、ICS 订阅' },
  { dir: 'Duty', name: 'DutyView', title: '值日表', icon: '🧹', desc: '值日编排、轮换规则、打印导出' },
  { dir: 'Funds', name: 'FundsView', title: '班费使用情况', icon: '💴', desc: '收支记录、附件凭证、统计图表、导出' },
  { dir: 'Vote', name: 'VoteView', title: '班级投票', icon: '🗳️', desc: '单选/多选、匿名/实名、实时统计' },
  { dir: 'Activities', name: 'ActivitiesView', title: '活动接龙', icon: '🎪', desc: '报名管理、人数限制、热门标签、导出名单' },
  { dir: 'Me', name: 'MeView', title: '我的', icon: '👤', desc: '个人资料、签名、生日、性别、修改密码' },
  { dir: 'Admin', name: 'AdminView', title: '后台管理', icon: '🛠️', desc: '用户/角色/公告/课表同步/职位/日志/备份/推送/AI管理' },
  { dir: 'Stats', name: 'StatsView', title: '统计', icon: '📊', desc: '作业量统计、活跃度分析、趋势图表' },
  { dir: 'Weather', name: 'WeatherView', title: '天气', icon: '🌤️', desc: '实时天气、7天预报、空气质量、生活指数' },
  { dir: 'Guide', name: 'GuideView', title: '使用说明', icon: '📖', desc: '平台功能介绍、操作指南、常见问题' },
  { dir: 'Changelog', name: 'ChangelogView', title: '更新日志', icon: '📜', desc: '版本历史、新功能、修复记录' },
  { dir: 'Download', name: 'DownloadView', title: '桌面版下载', icon: '💻', desc: 'Windows/macOS/Linux 客户端下载' },
  { dir: 'Support', name: 'SupportView', title: '技术支持', icon: '🛟', desc: '反馈建议、Bug 报告、联系方式' }
]

pages.forEach(p => {
  const content = `<script setup lang="ts">
import PortalLayout from '@layouts/PortalLayout.vue'
import { onMounted } from 'vue'
import { useTheme } from '@composables/useTheme'

const { init } = useTheme()
onMounted(init)
</script>

<template>
  <PortalLayout>
    <template #title>${p.title}</template>

    <div class="page-container animate-fade-up">
      <div class="card p-6 lg:p-8 text-center animate-pop-in">
        <div class="text-6xl mb-4">${p.icon}</div>
        <h2 class="text-2xl font-extrabold text-text-primary-light dark:text-text-primary-dark mb-2">${p.title}</h2>
        <p class="text-muted mb-6">${p.desc}</p>
        <div class="text-sm text-muted">🚧 页面开发中...</div>
      </div>
    </div>
  </PortalLayout>
</template>`

  const path = `D:/Coding Workspace/班级门户重构/apps/web/src/pages/${p.dir}/${p.name}.vue`
  writeFileSync(path, content, 'utf8')
  console.log(`Created: ${p.dir}/${p.name}.vue`)
})