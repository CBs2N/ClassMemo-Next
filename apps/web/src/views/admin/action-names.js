// 操作日志动作 id → 中文名。
//
// 整表照搬线上 legacy（apps/web/src/legacy/AdminView--qWGfZWL.js 里的 qt 映射），
// 一条都不能少：日志表格和 UsersTab 的「最后动作」都靠它把英文动作 id 翻成人话。
// 新增后端动作时同步在这里补一条。
export const ACTION_NAMES = {
  login: '登录',
  logout: '登出',
  access: '访问',
  setup: '初始设置',
  edit_memo: '编辑备忘录',
  override_memo: '今日默认显示',
  set_timetable: '保存课表',
  set_term: '学期设置',
  add_swap: '新增换课',
  del_swap: '删除换课',
  add_announcement: '发布公告',
  del_announcement: '删除公告',
  del_announcement_expired: '公告过期清理',
  set_countdown: '倒计时设置',
  add_finance: '新增收支',
  del_finance: '删除收支',
  add_fund: '新增班费',
  del_fund: '删除班费',
  reset_user: '重置账号',
  create_user: '创建用户',
  set_role: '设置权限',
  set_position_limit: '设置职位名额',
  change_password: '修改密码',
  change_username: '修改账号',
  set_duty: '保存值日表',
  set_duty_jobs: '值日分工模板',
  set_holidays: '保存假期设置',
  sync_holidays: '同步法定假日',
  import_holiday_preset: '导入校历预设',
  add_attachment: '上传附件',
  del_attachment: '删除附件',
  set_att_expiry: '调整附件到期',
  set_ai_chat: 'AI 助手设置',
  ai_chat: 'AI 对话',
  ai_retry: 'AI 空回答重试',
  ai_empty: 'AI 未返回内容',
  ai_error: 'AI 模型报错',
  ai_ctx_error: 'AI 数据构建出错',
  ai_ctx_short: 'AI 上下文过短',
  clean_astrbot_sessions: '清理 AstrBot 会话',
  set_client_download: '下载信息设置',
  set_push: '推送设置',
  test_push: '测试推送',
  daily_push: '每日定时推送',
  run_backup: '手动备份',
  set_syslog_path: '日志路径设置',
  add_long_hw: '新增长作业',
  del_long_hw: '删除长作业',
  add_vote: '发起投票',
  vote: '参与投票',
  del_vote: '删除投票',
  add_wall: '发布留言',
  del_wall: '删除留言',
  report_dm: '举报悄悄话',
  reveal_dm_sender: '查看匿名悄悄话发件人',
  export_dm: '导出聊天记录',
  import_dm: '导入聊天记录',
  add_wall_reply: '回复留言',
  del_wall_reply: '删除留言回复',
  set_profile: '修改昵称设置',
  set_anon_code: '修改匿名代号',
  set_home_layout: '保存主页布局',
  restore_memo: '恢复历史版本',
  delete_user: '删除账号',
}

/**
 * 动作 id → 中文名。
 * 表里没有的：把下划线换成空格当兜底，再不行给「未知操作」。
 * 与 legacy 的 Dt() 口径完全一致。
 */
export function actionText(id) {
  const s = String(id || '')
  return ACTION_NAMES[s] || s.replace(/_/g, ' ') || '未知操作'
}
