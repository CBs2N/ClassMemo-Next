import { apiGet, apiPost, apiPut, apiPatch, apiDelete, apiForm, apiBlob } from './client';

import type {
  // Auth
  User,
  LoginRequest,
  LoginResponse,
  CompleteSetupRequest,
  Position,
  ProfileUpdateRequest,
  ChangePasswordRequest,
  // Timetable
  ScheduleEntry,
  SwapRecord,
  SwapRequest,
  TimetableResponse,
  Holiday,
  CourseState,
  // Memo
  Memo,
  HomeworkDone,
  HomeworkItem,
  LongHomework,
  OverrideSettings,
  MemoHistory,
  Attachment,
  UploadProgress,
  // Messages
  MessageThread,
  Message,
  WallPost,
  WallReply,
  Friend,
  UserProfile,
  SearchUser,
  // Announcements
  Announcement,
  AnnouncementLevel,
  // Birthday
  BirthdayUser,
  BirthdayWish,
  // Duty
  DutyEntry,
  DutySchedule,
  // Finance
  FundRecord,
  FundSummary,
  FinanceRecord,
  // Vote
  Vote,
  VoteOption,
  VoteResult,
  // Activity
  Activity,
  ActivityParticipant,
  // Calendar
  CalendarEvent,
  // Countdown
  Countdown,
  // Weather
  WeatherResponse,
  WeatherSettings,
  // AI
  AIMessage,
  AIChatRequest,
  AIChatResponse,
  AIStatus,
  AIContextPreview,
  AIStats,
  // Stats
  StatsRange,
  HomeworkStats,
  // Admin
  AdminUser,
  AdminLog,
  SystemLog,
  BackupInfo,
  PushConfig,
  TermSettings,
  PositionLimit,
  DmReport,
  // Settings
  AppSettings,
  // Device
  DeviceDetection,
} from '@types';

// ========== 认证 API ==========
export const authApi = {
  login: (data: LoginRequest) => apiPost<LoginResponse>('/api/login', data),
  logout: () => apiPost('/api/logout'),
  me: () => apiGet<{ user: User }>('/api/me'),
  completeSetup: (data: CompleteSetupRequest) =>
    apiPost<{ user: User }>('/api/complete-setup', data),
  getPositions: () => apiGet<{ positions: Position[] }>('/api/positions'),
  updateProfile: (data: ProfileUpdateRequest) => apiPut<{ user: User }>('/api/me/profile', data),
  updateSignature: (signature: string) =>
    apiPut<{ user: User }>('/api/me/signature', { signature }),
  updateBirthday: (birthday: string) => apiPut<{ user: User }>('/api/me/birthday', { birthday }),
  updateGender: (gender: string) => apiPut<{ user: User }>('/api/me/gender', { gender }),
  changePassword: (data: ChangePasswordRequest) => apiPost('/api/change-password', data),
};

// ========== 课程表 API ==========
export const timetableApi = {
  get: () => apiGet<TimetableResponse>('/api/timetable'),
  update: (timetable: ScheduleEntry[] | null) => apiPut('/api/timetable', { timetable }),
  getSwaps: () => apiGet<{ swaps: SwapRecord[] }>('/api/timetable/swaps'),
  createSwap: (data: SwapRequest) => apiPost<{ swap: SwapRecord }>('/api/timetable/swaps', data),
  deleteSwap: (id: number) => apiDelete(`/api/timetable/swaps/${id}`),
  getHolidays: () => apiGet<{ holidays: Holiday[] }>('/api/holidays'),
  syncHolidays: (year: number) => apiPost('/api/holidays/sync', { year }),
  setHolidays: (holidays: Holiday[]) => apiPut('/api/holidays', { holidays }),
  getPreset: (year: number) => apiGet<{ holidays: Holiday[] }>('/api/holidays/preset', { year }),
  getCurrentState: () => apiGet<CourseState>('/api/timetable/state'),
};

// ========== 作业/备忘录 API ==========
export const memoApi = {
  getToday: () =>
    apiGet<{ date: string; memos: Memo[]; done: HomeworkDone; longHomeworks: LongHomework[] }>(
      '/api/today'
    ),
  getMemo: (date: string) =>
    apiGet<{ memos: Memo[]; done: HomeworkDone; longHomeworks: LongHomework[] }>(
      `/api/memo?date=${encodeURIComponent(date)}`
    ),
  saveMemo: (date: string, subject: string, content: string) =>
    apiPost('/api/memo', { date, subject, content }),
  updateMemo: (date: string, subject: string, content: string) =>
    apiPut('/api/memo', { date, subject, content }),
  toggleHomeworkDone: (date: string, subject: string, done: boolean, items?: HomeworkItem[]) =>
    apiPost('/api/homework-done', { date, subject, done, items }),
  toggleLongHomework: (id: number, done: boolean) =>
    apiPost('/api/homework-done', { longId: id, done }),
  getOverride: () => apiGet<OverrideSettings>('/api/override'),
  setOverride: (date: string, days: number) => apiPut('/api/override', { date, days }),
  clearOverride: () => apiPut('/api/override', { date: null }),
  getHistory: (date: string, subject: string) =>
    apiGet<{ history: MemoHistory[] }>(
      `/api/memo-history?date=${encodeURIComponent(date)}&subject=${encodeURIComponent(subject)}`
    ),
  restoreHistory: (date: string, subject: string, index: number) =>
    apiPost('/api/memo-history/restore', { date, subject, index }),
  getLongHomeworks: () => apiGet<{ longHomeworks: LongHomework[] }>('/api/long-homeworks'),
  createLongHomework: (subject: string, content: string, due: string) =>
    apiPost('/api/long-homeworks', { subject, content, due }),
  deleteLongHomework: (id: number) => apiDelete(`/api/long-homeworks/${id}`),
  uploadAttachment: (formData: FormData, onProgress?: (p: UploadProgress) => void) =>
    apiForm<{ attachment: Attachment }>('/api/attachments', formData),
  deleteAttachment: (date: string, subject: string, id: string) =>
    apiDelete(`/api/attachments/${encodeURIComponent(date)}/${encodeURIComponent(subject)}/${id}`),
  updateAttachmentExpiry: (date: string, subject: string, id: string, expiresAt: string) =>
    apiPatch(`/api/attachments/${encodeURIComponent(date)}/${encodeURIComponent(subject)}/${id}`, {
      expiresAt,
    }),
};

// ========== 消息中心 API ==========
export const messagesApi = {
  getThreads: () => apiGet<{ threads: MessageThread[] }>('/api/messages'),
  getThread: (threadId: string) =>
    apiGet<{
      messages: Message[];
      otherName: string;
      canReveal: boolean;
      blocked: boolean;
      blockedMe: boolean;
    }>(`/api/messages/thread/${encodeURIComponent(threadId)}`),
  sendMessage: (threadId: string, text: string) =>
    apiPost<{ message: Message }>(`/api/messages/thread/${encodeURIComponent(threadId)}`, { text }),
  sendNewMessage: (to: number, text: string, anonymous: boolean) =>
    apiPost<{ thread: string; message: Message }>('/api/messages', { to, text, anonymous }),
  deleteThread: (threadId: string) =>
    apiDelete(`/api/messages/thread/${encodeURIComponent(threadId)}`),
  blockThread: (threadId: string, blocked: boolean) =>
    apiPost('/api/messages/block', { thread: threadId, blocked }),
  reportMessage: (messageId: string, reason: string) =>
    apiPost(`/api/messages/${messageId}/report`, { reason }),
  revealAnonymous: (threadId: string) =>
    apiPost<{ name: string }>(`/api/messages/thread/${encodeURIComponent(threadId)}/reveal`),
  exportThread: (threadId: string) =>
    apiGet<unknown>(`/api/messages/export?thread=${encodeURIComponent(threadId)}`),
  importThread: (threadId: string, data: unknown) =>
    apiPost(`/api/messages/import`, { thread: threadId, data }),
  getFriends: () => apiGet<{ friends: Friend[] }>('/api/friends'),
  addFriend: (userId: number) => apiPost('/api/friends', { userId }),
  removeFriend: (userId: number) => apiDelete(`/api/friends/${userId}`),
  searchUsers: (q: string) =>
    apiGet<{ users: SearchUser[] }>(`/api/users/search?q=${encodeURIComponent(q)}`),
  getProfile: (userId: number) => apiGet<{ profile: UserProfile }>(`/api/users/${userId}/profile`),
  getContacts: () =>
    apiGet<{ users: Array<{ id: number; name: string; position?: string }> }>(
      '/api/messages/contacts'
    ),
};

// ========== 留言墙 API ==========
export const wallApi = {
  getList: () => apiGet<{ messages: WallPost[] }>('/api/wall'),
  getPost: (id: number) =>
    apiGet<{ post: WallPost; replies: WallReply[]; replyCount: number }>(`/api/wall/${id}`),
  createPost: (content: string, anonymous: boolean, device: DeviceDetection) =>
    apiPost<{ post: WallPost }>('/api/wall', { content, anonymous, device }),
  deletePost: (id: number) => apiDelete(`/api/wall/${id}`),
  createReply: (postId: number, content: string, anonymous: boolean) =>
    apiPost<{ reply: WallReply }>(`/api/wall/${postId}/replies`, { content, anonymous }),
  deleteReply: (postId: number, replyId: number) =>
    apiDelete(`/api/wall/${postId}/replies/${replyId}`),
  markSeen: (ids: number[]) => apiPost('/api/announcements/seen', { ids }),
};

// ========== 公告 API ==========
export const announcementApi = {
  getList: () => apiGet<{ announcements: Announcement[] }>('/api/announcements'),
  create: (title: string, content: string, expiresAt: string | null, level: AnnouncementLevel) =>
    apiPost<{ announcement: Announcement }>('/api/announcements', {
      title,
      content,
      expiresAt,
      level,
    }),
  delete: (id: number) => apiDelete(`/api/announcements/${id}`),
  uploadAttachment: (announcementId: number, formData: FormData) =>
    apiForm<{ attachment: Attachment }>(
      `/api/announcements/${announcementId}/attachments`,
      formData
    ),
  deleteAttachment: (announcementId: number, attachmentId: string) =>
    apiDelete(
      `/api/announcements/${announcementId}/attachments/${encodeURIComponent(attachmentId)}`
    ),
  markSeen: (ids: number[]) => apiPost('/api/announcements/seen', { ids }),
};

// ========== 生日 API ==========
export const birthdayApi = {
  get: () => apiGet<{ users: BirthdayUser[] }>('/api/birthday'),
  addWish: (text: string) => apiPost('/api/birthday/wish', { text }),
  deleteWish: () => apiDelete('/api/birthday/wish'),
};

// ========== 值日 API ==========
export const dutyApi = {
  get: () => apiGet<DutySchedule>('/api/duty'),
  update: (entries: DutyEntry[]) => apiPut('/api/duty', { entries }),
};

// ========== 班费/财务 API ==========
export const financeApi = {
  getFunds: () => apiGet<{ records: FundRecord[]; summary: FundSummary }>('/api/funds'),
  createFund: (date: string, type: 'income' | 'expense', amount: number, desc: string) =>
    apiPost('/api/funds', { date, type, amount, desc }),
  deleteFund: (id: number) => apiDelete(`/api/funds/${id}`),
  uploadFundAttachment: (recordId: number, formData: FormData) =>
    apiForm<{ attachment: Attachment }>(`/api/funds/${recordId}/attachments`, formData),
  deleteFundAttachment: (recordId: number, attachmentId: string) =>
    apiDelete(`/api/funds/${recordId}/attachments/${encodeURIComponent(attachmentId)}`),
  getFinance: () => apiGet<{ records: FinanceRecord[]; summary: FundSummary }>('/api/finance'),
  createFinance: (date: string, type: 'income' | 'expense', amount: number, desc: string) =>
    apiPost('/api/finance', { date, type, amount, desc }),
  deleteFinance: (id: number) => apiDelete(`/api/finance/${id}`),
};

// ========== 投票 API ==========
export const voteApi = {
  getList: () => apiGet<{ votes: Vote[] }>('/api/vote'),
  getVote: (id: number) => apiGet<VoteResult>(`/api/vote/${id}`),
  create: (data: {
    title: string;
    type: 'single' | 'multi';
    anonymous: boolean;
    deadline: string;
    options: string[];
  }) => apiPost<{ vote: Vote; ok: boolean }>('/api/vote', data),
  vote: (id: number, optionIds: number[]) => apiPost(`/api/vote/${id}`, { optionIds }),
  getResults: (id: number) => apiGet<VoteResult>(`/api/vote/${id}/results`),
};

// ========== 活动接龙 API ==========
export const activityApi = {
  getList: () => apiGet<{ activities: Activity[] }>('/api/activities'),
  create: (data: { title: string; desc: string; limit: number | null; deadline: string }) =>
    apiPost<{ activity: Activity; ok: boolean }>('/api/activities', data),
  join: (id: number) => apiPost(`/api/activities/${id}/join`),
  leave: (id: number) => apiPost(`/api/activities/${id}/leave`),
  kick: (id: number, userId: number) => apiPost(`/api/activities/${id}/kick`, { userId }),
};

// ========== 班级日历 API ==========
export const calendarApi = {
  getEvents: () => apiGet<{ events: CalendarEvent[] }>('/api/calendar'),
  createEvent: (event: Omit<CalendarEvent, 'id'>) => apiPost('/api/calendar', event),
  updateEvent: (id: number, event: Partial<CalendarEvent>) => apiPut(`/api/calendar/${id}`, event),
  deleteEvent: (id: number) => apiDelete(`/api/calendar/${id}`),
};

// ========== 倒计时 API ==========
export const countdownApi = {
  get: () => apiGet<{ countdowns: Countdown[] }>('/api/countdown'),
  create: (title: string, targetDate: string, color?: string) =>
    apiPost('/api/countdown', { title, targetDate, color }),
  update: (id: number, data: Partial<Countdown>) => apiPut(`/api/countdown/${id}`, data),
  delete: (id: number) => apiDelete(`/api/countdown/${id}`),
};

// ========== 天气 API ==========
export const weatherApi = {
  get: (force?: boolean) => apiGet<WeatherResponse>(`/api/weather${force ? '?refresh=1' : ''}`),
  getSettings: () => apiGet<WeatherSettings>('/api/weather/settings'),
  updateSettings: (city: string) => apiPut('/api/weather/settings', { city }),
};

// ========== AI API ==========
export const aiApi = {
  getStatus: () => apiGet<AIStatus>('/api/ai/status'),
  chat: (data: AIChatRequest) => apiPost<AIChatResponse>('/api/ai/chat', data),
  getContextPreview: () => apiGet<AIContextPreview>('/api/ai/context-preview'),
  getHistory: () =>
    apiGet<{ chats: Array<{ id: string; messages: AIMessage[]; updatedAt: string }> }>(
      '/api/ai-chat'
    ),
  saveChat: (id: string, messages: AIMessage[]) => apiPost('/api/ai-chat', { id, messages }),
  getStats: () => apiGet<AIStats>('/api/admin/ai-stats'),
  test: (model: string, prompt: string) => apiPost('/api/ai/test', { model, prompt }),
  getAstrbotSessions: () =>
    apiGet<{ sessions: Array<{ id: string; userId: number; createdAt: string }> }>(
      '/api/admin/astrbot-sessions'
    ),
  cleanAstrbotSessions: (ids: string[]) => apiPost('/api/admin/astrbot-sessions/clean', { ids }),
};

// ========== 统计 API ==========
export const statsApi = {
  get: (days: number) => apiGet<HomeworkStats>(`/api/stats?days=${days}`),
};

// ========== 后台管理 API ==========
export const adminApi = {
  // 用户管理
  getUsers: () => apiGet<{ users: AdminUser[] }>('/api/admin/users'),
  deleteUser: (userId: number) => apiDelete(`/api/admin/users/${userId}`),
  resetUser: (userId: number) => apiPost('/api/admin/reset-user', { userId }),
  createUser: (
    username: string,
    password: string,
    roleLevel: number,
    position?: string,
    position2?: string
  ) => apiPost('/api/admin/create-user', { username, password, roleLevel, position, position2 }),
  setRole: (userId: number, roleLevel: number) =>
    apiPost('/api/admin/set-role', { userId, roleLevel }),
  setGender: (userId: number, gender: string) =>
    apiPost('/api/admin/set-gender', { userId, gender }),

  // 公告管理
  getAnnouncements: () => apiGet<{ announcements: Announcement[] }>('/api/announcements'),

  // 课表同步
  syncFromServer: (serverUrl: string) => apiPost('/api/timetable/sync', { serverUrl }),
  restoreBackup: () => apiPost('/api/timetable/restore-backup'),
  getSyncStatus: () => apiGet<{ status: string; lastSync?: string }>('/api/timetable/sync-status'),
  setAutoSync: (enabled: boolean) => apiPut('/api/timetable/auto-sync', { enabled }),

  // 职位管理
  getPositions: () => apiGet<{ positions: Position[] }>('/api/admin/positions'),
  updatePositionLimits: (limits: PositionLimit[]) => apiPut('/api/position-limits', { limits }),

  // 日志
  getLogs: (limit?: number) =>
    apiGet<{ logs: AdminLog[] }>(`/api/admin/logs?limit=${limit || 300}`),
  getSyslog: (lines?: number) =>
    apiGet<{ logs: SystemLog[] }>(`/api/admin/syslog?lines=${lines || 300}`),
  setSyslogPath: (path: string) => apiPut('/api/admin/syslog', { path }),
  getRawLogs: (limit?: number) =>
    apiGet<{ logs: string[] }>(`/api/admin/raw-logs?limit=${limit || 5000}`),

  // 备份
  getBackups: () => apiGet<{ backups: BackupInfo[] }>('/api/backups'),
  runBackup: () => apiPost('/api/backups/run'),
  downloadBackup: (id: string) => apiBlob(`/api/backups/${encodeURIComponent(id)}/download`),

  // 推送
  getPushConfig: () => apiGet<PushConfig>('/api/push'),
  updatePushConfig: (config: PushConfig) => apiPut('/api/push', config),
  testPush: () => apiPost('/api/push/test'),

  // 学期设置
  getTerm: () => apiGet<TermSettings>('/api/term'),
  updateTerm: (data: TermSettings) => apiPut('/api/term', data),

  // 节假日同步
  getHolidays: () => apiGet<{ holidays: Holiday[] }>('/api/holidays'),
  syncHolidays: (year: number) => apiPost('/api/holidays/sync', { year }),

  // DM 举报
  getDmReports: () => apiGet<{ reports: DmReport[] }>('/api/admin/dm-reports'),
  handleDmReport: (id: number) => apiPost(`/api/admin/dm-reports/${id}/done`),

  // AI 管理
  getAiStats: () => apiGet<AIStats>('/api/admin/ai-stats'),
  getAstrbotSessions: () =>
    apiGet<{ sessions: Array<{ id: string; userId: number; createdAt: string }> }>(
      '/api/admin/astrbot-sessions'
    ),
  cleanAstrbotSessions: (ids: string[]) => apiPost('/api/admin/astrbot-sessions/clean', { ids }),
};

// ========== 技术支持 API ==========
export const supportApi = {
  submitFeedback: (data: { type: string; title: string; content: string; contact?: string }) =>
    apiPost('/api/feedback', data),
};

// ========== 设置 API (桌面端) ==========
export const settingsApi = {
  get: () => apiGet<AppSettings>('/api/settings'),
  update: (settings: Partial<AppSettings>) => apiPut('/api/settings', settings),
};

// 导出所有
export const api = {
  auth: authApi,
  timetable: timetableApi,
  memo: memoApi,
  messages: messagesApi,
  wall: wallApi,
  announcement: announcementApi,
  birthday: birthdayApi,
  duty: dutyApi,
  finance: financeApi,
  vote: voteApi,
  activity: activityApi,
  calendar: calendarApi,
  countdown: countdownApi,
  weather: weatherApi,
  ai: aiApi,
  stats: statsApi,
  admin: adminApi,
  support: supportApi,
  settings: settingsApi,
};

// 兼容旧代码的默认导出
export default api;
