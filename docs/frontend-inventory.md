# ClassMemo 旧前端功能清单（Vue 重写唯一依据）

> 勘察对象：`班级门户在线平台/ClassMemo/memo-app/public/`（只读，未做任何修改）
> 版本基线：`App.VERSION = 'v2.37'`（common.js，与后端 config.VERSION 一致）
> 勘察日期：2026-11-10

## 0. 文件总览

**HTML 页面（22 个）**：
activities.html、admin.html、ai.html、calendar.html、changelog.html、download.html、duty.html、finance.html、funds.html、guide.html、index.html、intro.html、login.html、me.html、memo.html、messages.html、stats.html、support.html、timetable.html、vote.html、wall.html、weather.html

**JS（js/ 下 18 个 + 根目录 sw.js）**：
- 共享：common.js、nav.js、richtext.js、sync.js、sw.js（Service Worker）
- 页面专属：app.js（=memo.html 逻辑）、home.js（=index.html 逻辑）、login.js、me.js、ai.js、md.js（Markdown 渲染器）、timetable.js、timetable-rules.js、funds.js、finance.js、weather.js、stats.js、admin.js
- 内联脚本页面（无专属 js 文件，逻辑写在 HTML 的 `<script>` 里）：duty.html、vote.html、activities.html、calendar.html、download.html、support.html、messages.html

**CSS（css/ 下 2 个）**：style.css（全局 60KB）、msgcenter.css（消息中心专用）

**注意**：任务书中提到的 profile/announcements/homework/friends/birthday/messages_admin/admin_logs/admin_dm 等页面**不存在独立 HTML**——它们分别对应：me.html（个人资料）、公告功能内嵌在 index.html 弹窗与 admin.html「公告管理」标签页、作业= memo.html、好友/悄悄话= messages.html、生日看板= index.html 主页块、admin_logs/admin_dm = admin.html 的「操作日志」「悄悄话举报」标签页。wall.html 与 intro.html 只是跳转壳。

---

## 1. 全站导航结构

### 1.1 桌面端侧边栏（仅 index.html 有常驻侧栏，宽屏 ≥880px）

`index.html` 的 `.side`（240px 宽、sticky、毛玻璃白底 rgba(255,255,255,.88)+blur(14px)，深色模式 rgba(23,30,46,.92)）。结构自上而下：

- 品牌区：📝 logo + 「我的班级」+ 副标「班级在线平台」
- 分组「学 习」：
  1. 🤖 AI 助手 → /ai.html
  2. 📝 备忘录 → /memo.html
  3. 🗓️ 课程表 → /timetable.html
  4. 🌤️ 天气 → /weather.html
- 分组「班 级」：
  5. 📅 班级日历 → /calendar.html
  6. 🧹 值日表 → /duty.html
  7. 💴 班费使用情况 → /funds.html
  8. 🗳️ 班级投票 → /vote.html
  9. 🎪 活动接龙 → /activities.html
  10. 💬 消息中心 → /messages.html（带未读红点 `#dmDot`，hidden 控制）
  11. 🛠️ 后台管理 → /admin.html（`#cardAdmin`，默认 hidden，仅 roleLevel≥1 显示；红色 danger 样式）
- 分组「更 多」：
  12. 👤 我的 → /me.html
  13. 💻 桌面版下载 → /download.html
  14. 📖 平台介绍 / 使用说明 → /guide.html
  15. 📜 更新日志 → /changelog.html
  16. 🛟 技术支持 → /support.html
- 底部 `.side-foot`：登录区 `#authArea`（已登录：user-chip「显示名 · 角色」+ 登出按钮 +（roleLevel≥1 时）「管理」链接；未登录：「登录」按钮 → /login.html）

**≤880px**：侧栏变顶栏（横向滚动导航、隐藏分组标签、品牌区横排）；再往下由 nav.js 抽屉接管（`.side`/`.side-nav` 被 `display:none !important` 隐藏）。

### 1.2 移动端抽屉导航（nav.js，全站注入）

除 login.html 外每个页面末尾都 `<script src="/js/nav.js">`。nav.js 自包含：自建 DOM+注入 CSS，≤880px 时出现汉堡按钮「☰」（插入到页面 `.header` 最前面；无 `.header` 则 fixed 左上角兜底）。抽屉宽 min(280px,84vw)，左滑出+遮罩，Esc/点遮罩/× 关闭，打开时锁 body 滚动。

抽屉条目与桌面侧栏**同一份顺序与图标**（GROUPS 常量），分组「学 习 / 班 级 / 更 多」完全一致；差异：
- 消息中心条目带未读红点 `#ndDmDot`
- 「🛠️ 后台管理」条目 `#ndAdmin` 默认 hidden，`syncAuth()` 拉 /api/me 后 roleLevel≥1 才显示
- 抽屉底部 `#ndFoot`：未登录→「登录」按钮；已登录→user-chip（nickname||displayName||username，textContent 填充）+「登出」按钮（POST /api/logout 后 location.reload()）
- 当前页高亮：按 location.pathname 与 href 比对（`/` 视作 /index.html），查询串/hash 不参与
- resize 回桌面档时自动 close（清 body overflow）

### 1.3 其它页面的顶栏（非 index）

统一 `.header`（grid 三列：左「← 返回主页」链接、中标题、右 `.auth-area` 登录区），sticky、毛玻璃。登录区由各页脚本自行填充（user-chip 显示名 + 登出按钮；未登录显示「登录」按钮）。memo.html 额外有 `#authArea` 且 roleLevel≥1 显示「管理」链接。

### 1.4 页脚

- index.html：`.portal-footer`：左「Powered By CBs2N · <版本号>」，右「💰 收支 · 赞助」链接 → /finance.html
- 其它页：`.footer` 三段式（memo.html 左段有「使用说明 /guide.html」「更新日志 /changelog.html」按钮；support.html/download.html 左段同样有这两个链接），中段版本号

### 1.5 主题切换

common.js `ensureThemeUI()` 在 body 末尾注入浮动按钮 `#themeToggle`（🌙/☀️），localStorage 键 `cb2n-theme`；每页 `<head>` 内联脚本在渲染前预设 `document.documentElement.dataset.theme='dark'` 防闪烁。

---

## 2. 共享逻辑清单（common.js 逐项）

`window.App = { VERSION:'v2.37', WEEK:['日','一','二','三','四','五','六'] }`

1. **SUBJECT_META / subjectIcon(name)**：12 科图标映射（语文📖 数学📐 英语🔤 物理⚛️ 化学🧪 生物🧬 地理🌍 政治⚖️ 历史🏛️ 艺术🎨 信息💻 心理🧠），未知学科回退 📌。
2. **api(url, opts)**：fetch 封装，`credentials:'same-origin'`，默认 Content-Type: application/json。非 2xx：若 401 且 body.needLogin → `showLoginGate()` 并返回**永不 resolve 的 Promise**（挂起调用链，登录成功后整页 reload）；否则 throw Error(data.error || '请求失败 (status)')。
3. **showLoginGate(reason)**：全屏登录遮罩（z-index 2147483000，行内样式防旧 CSS 缓存），账号+密码+错误提示+登录按钮，回车提交；POST /api/login 成功且 `firstLogin` → 跳 /login.html（走首次登录选职位流程），否则 location.reload()。login.html 自身不弹。
4. **gateCheck()**：DOMContentLoaded 时执行（login.html 跳过）：GET /api/me，无 user 则 showLoginGate()；网络异常不弹（离线容忍）。
5. **设备识别 detectDevice()**：结果 `{os, browser}` 缓存于 sessionStorage `cb2n-device`。优先级：桌面客户端桥 `window.memoDesktop.getDeviceInfo()`（Electron/客户端上报真实 Windows build）→ UA-CH getHighEntropyValues(['platformVersion'])（Win: ≥13=Win11、1~10=Win10；macOS/Android 主版本；ChromeOS）→ 纯 UA 正则（detectOS/detectBrowser，注意 Edge/OPR/微信/QQ/UC/华为/小米/三星/Firefox/CriOS/FxiOS/Chrome/Safari 的判定顺序；iPadOS 靠 maxTouchPoints 识别）。仅展示用（留言墙设备标签）。
6. **微信内置浏览器提示 wechatHint()**：UA 含 MicroMessenger 时底部固定横幅（深色 #1f2733），推荐 Edge/Safari 并给出分步指引（iOS: 「···」→在 Safari 中打开；安卓: 「···」→在浏览器打开→选 Edge），可关闭，关闭后 24h 不再出现（localStorage `cb2n-wx-hint` 存时间戳）。
7. **toast(msg, ms=2400, type)**：顶部居中胶囊（#1f2733 深底白字，圆角 30px，z-index 9999），淡出。
8. **showImage(url, name)**：全站图片灯箱（#imgLightbox，黑遮罩 86%，点任意处/Esc 关闭），留言墙/班费凭据/公告附件/作业附件的图片都用它，不开新标签页；文件类附件用 `download` 属性直接下载。
9. **fmtCnDate(dateStr)**：'2026-09-03' → '2026年9月3日 周三'。
10. **escapeText(s)**：仅转义 & < >（**不转义引号**——各页面自己补 escAttr/attr 转 " '）。
11. **主题**：getTheme/setTheme/ensureThemeUI + initThemeEarly IIFE（见 1.5）。
12. **Service Worker 注册**：https 或 localhost/127.0.0.1 下注册 /sw.js。
13. **connectSync(onMessage, onReconnect)**：WebSocket 连 `ws(s)://<host>/ws`；断线 3s 自动重连（构造失败 4s）。`onReconnect` 仅在「曾连上过又断了」后触发（首连不触发，因页面初始化本来就会拉数据）——用于补拉断线期间漏掉的推送。
14. **linkIcon/renderLinks(links)**：正文链接卡片渲染（服务端 parseLinks 已识别好，前端不拼 URL）。audio/video → `.link-card` + iframe 嵌入（网易云/QQ音乐/B站，allow autoplay、referrerpolicy=no-referrer、lazy）；image → `.link-img`（lazy+no-referrer，onerror 加 .bad 类）；其它 → `.link-plain` 普通外链。图标 🎵/📺/🔗。
15. **roleText(level)**：2=超级管理员、1=管理员、0=普通用户、其它=未设置。
16. **hasPerm(user, perm)**：职位专项权限——roleLevel≥1 恒通过，否则查 user.perms 数组（duty.html 用 hasPerm(me,'duty') 控制编辑按钮）。
17. **未读悄悄话红点 dmUnreadBadge()（IIFE，全站）**：裸 fetch GET /api/messages/unread（不能用 api() 以免后台轮询弹登录框）；轮询 30s 一次 + visibilitychange 回到前台时刷新 + 暴露 `window.memoRefreshUnread()` 供 WS 收到 dm 事件时立即刷新。作用元素：`#dmDot`（主页侧栏）、`#ndDmDot`（抽屉）、`[data-dm-dot]`（通用钩子）；hidden 控制显隐，title 显示「N 条未读悄悄话」，dataset.n 存数量；MutationObserver 盯 body（抽屉晚渲染），50ms 合并。
18. **sw.js**：缓存名 `memo-cache-v5`；install skipWaiting；activate 清旧缓存+claim；fetch 策略=网络优先（`cache:'no-cache'` 强制 ETag 校验，避免 max-age=60 造成版本滞后），仅缓存同源 GET 成功响应，/api 开头与非 GET 不拦截，跨域不拦截，离线回退 caches.match。

**sync.js**：`initSync(onUpdate)` 仅是 connectSync 的薄包装（memo.html 使用）。

**WebSocket 广播事件类型汇总（前端监听的 msg.type）**：
| 事件 type | 监听页面 | 行为 |
|---|---|---|
| memo-update | memo.html | 非本人编辑时显示顶部横幅「备忘录有更新（日期），点击刷新」，点击 reload |
| longhw | memo.html（重载长作业）、calendar.html（重载事件） | |
| announcement | index.html（loadNotices+弹未读）、calendar.html | |
| home-layout | index.html（重载布局） | |
| dm | index.html（toast「💬 X 给你发了悄悄话」+刷新红点）、messages.html（右下角通知卡片/刷新会话）、activities.html（顺带 load()） | |
| timetable | timetable.html（重载课表） | |
| holidays | timetable.html（重载假期）、calendar.html | |
| duty | duty.html（非编辑态时重载） | |
| funds | funds.html（重载） | |
| vote | vote.html（重载） | |
| wall | messages.html（墙/详情刷新） | |
| activities | activities.html（重载） | |
| countdown | calendar.html（重载事件） | |

---

## 3. 逐页清单

### 3.1 login.html —— 登录页（login.js）

- **用途**：账号密码登录 + 首次登录选职位/设密码。
- **API**：POST /api/login（body: username,password；响应含 firstLogin 标记）；GET /api/positions（职位列表：position/limit/used/available，limit=null 不限额）；POST /api/complete-setup（body: position, position2, newPassword）。
- **UI 区块**：居中 panel；`#loginForm`（账号/密码/登录按钮，账号占位「姓名拼音首字母+学号」）；`#setupForm`（首次登录：职位下拉（显示「职位（used/limit）」、已满 disabled、默认选第一个可用）、第二职位下拉（仅当主职位≠「我不是以上职位」时出现，不含主职位，可不选）、新密码≥6 位+确认、提交按钮）；`#alert` 错误区。
- **交互**：回车链（账号→密码→提交）；firstLogin 成功后 location.href='/'；common.js 的登录遮罩遇到 firstLogin 也会跳到这里。
- **权限**：无（登录页不装抽屉、不弹登录门）。
- **跳转**：成功 → /（index.html）。

### 3.2 index.html —— 班级门户主页（home.js）

- **用途**：信息聚合门户，内容块顺序/显隐由服务端配置驱动。
- **API**：GET /api/me；POST /api/logout；GET /api/greeting（节日祝福文案，空则隐藏横幅）；GET /api/home-layout（{blocks:[{id,type:builtin|text|link,key?,hidden?,title?,text?,url?,desc?}], canEdit}）；GET /api/today；GET /api/memo?date=；GET /api/homework-done?date=；GET /api/duty；GET /api/birthday（{people:[{name,isSelf}],wishes:[{name,text,mine}],mine}）；POST /api/birthday/wish（{text}，≤60 字）；DELETE /api/birthday/wish（撤回）；GET /api/countdown（{enabled,items:[{label,date,daysLeft}]}）；GET /api/announcements（含 active/seen/attachments/level）；POST /api/announcements/seen（{ids}，关闭新公告弹窗时标记）；DELETE /api/announcements/{id}/attachments/{aid}（管理员删公告附件）。共 16 个 method+path。
- **WS**：announcement（重拉公告+弹未读）、home-layout（重渲染块）、dm（toast+memoRefreshUnread）。整页只开一条 WS（onHomeSync 分发器）。
- **UI 区块**（块顺序由 /api/home-layout 决定，接口挂掉用兜底顺序 greeting/countdown/progress/weather/birthday/homework/duty/notices）：
  - 节日横幅 `#festivalBanner`（不进布局配置，恒先显示）
  - 小条组 `.hb-strip`：问候语（按时段：夜深了/早上好/中午好/下午好/晚上好）、倒计时药丸（daysLeft=0 显示「就是今天」，负数过滤，升序）、学期进度行（「今天是 X学年第w周第d天（合第N天）· 本学期共X天 · 进度x%」+进度条；term.configured=false 隐藏）
  - 🌤️ 天气块：GET /api/weather 简要（当前温度/图标/城市/今日温差/降水概率/后 3 天），整块可点 → /weather.html；失败整块隐藏
  - 🎂 生日块：仅当天有人生日时出现；蛋糕弹跳动画；祝福接龙列表（自己的高亮「我」加粗）、输入框+「送祝福/更新」+「撤回」（d.mine 存在时）；自己生日文案说「今天是你生日」
  - 📝 今日作业块：**只读**（打勾在备忘录页）；一科一卡（`.hw-grid` 无缝网格），≥4 条分两栏、≥32 字加宽；富文本颜色/高亮保留（richtext.js rtLines）；已完成科绿底+划线+「✓ 已完成」；点卡 → /memo.html?date=；顶部「✓ 已完成 n/N 科」
  - 🧹 今日值日块：按 todaySchoolDay（调休=补的那天，dow 非 1-5 显示「今天不上课」）+ 单双周（termWeek 奇偶）取 jobs，渲染「任务：负责人」chip
  - 📢 班级公告块：列表（级别排序 urgent>important>normal、同级按时间倒序；📎N 附件徽标；80 字截断）；点卡 → 公告详情模态（全文+图片灯箱/文件下载+管理员删除附件按钮+meta）
  - 新公告弹窗：未读公告一次性列出（多条不叠窗），紧急公告红描边+呼吸动画；关闭即 POST seen；WS 收到新公告也弹
  - 自定义块：text（标题+pre-wrap 文本）、link（仅 http(s) 白名单，非法链接显示「链接无效」不可点）
- **权限**：全部登录可见；后台管理入口 roleLevel≥1；公告附件删除 roleLevel≥1；canEdit 仅提示后台可改布局。
- **跳转**：侧栏全导航；天气块→weather.html；作业卡→memo.html?date=；finance.html（页脚）。

### 3.3 memo.html —— 备忘录（app.js，核心页）

- **用途**：每日作业查看/编辑/打勾/附件/长作业/历史版本/默认显示管理。
- **API**（17 个）：GET /api/me；POST /api/logout；GET /api/today；GET /api/memo?date=（返回 date/isYesterday/term/memos{学科:{content,last_edit_time,last_editor,attachments[]}}/subjects/overrideActive/overrideDate/overrideFrom/overrideTo）；POST /api/memo（{date,subject,content}，content 为 `<div>一行一条</div>` 富文本）；GET /api/homework-done?date=；POST /api/homework-done（{date,subject,done,items[]} 或 {date,longId,done}）；GET /api/override；PUT /api/override（{date,days} 或 {date:null} 清除）；GET /api/long-homeworks；POST /api/long-homeworks（{subject,content,due}）；DELETE /api/long-homeworks/{id}；GET /api/memo-history?date=&subject=；POST /api/memo-history/restore（{date,subject,index}）；POST /api/attachments（FormData: date/subject/file，XHR 带进度）；GET /api/attachments/{date}/{subject}/{id}；DELETE /api/attachments/{date}/{subject}/{id}；PATCH /api/attachments/{date}/{subject}/{id}（{expiresAt: 'YYYY-MM-DD'|'never'}）。
- **WS**：memo-update（他人编辑→顶部更新横幅点击 reload）、longhw（重拉长作业）。
- **URL 参数**：?date=YYYY-MM-DD（日历跳转直达某天）、?subject=学科（课程表跳转直达打开该科详情）。
- **UI 区块**：顶栏（问候语 pill、完成进度 pill「✅ 已完成 n/N（x%）」带渐变底、统计链接→stats.html、返回今天按钮、日期选择器）；日期大字+左右翻页（‹ ›）+「（昨日备忘录）」标记；学期进度行；override 提示条+「📌 默认显示设置」按钮（roleLevel≥1）；打勾待同步提示条 `#syncTip`（断网时「⚠ N 项打勾还没同步…点这里重试」）；学科卡片网格（图标+预览 60 字截断保留颜色+整科打勾圆点+长作业角标 📌n）；更新横幅；学科详情模态；长作业浮层（独立于模态层级）；默认显示管理面板；恭喜弹窗（canvas 礼炮+彩带+烟花 6 秒自停，prefers-reduced-motion 关闭）。
- **关键交互**：
  - 打勾体系：整科勾/逐项勾（行数=条数口径）双向同步；localStorage（键 `<user>:done`，格式 `日期/学科`、`日期/学科/序号`、`long/id`）+ 服务端 /api/homework-done 双写；离线 pending 队列（`<user>:done:pending`）串行补传（flushChain 防乱序，版本号 v 防误删）、window online 事件自动重试；全部完成弹恭喜（长作业不拦、仅提醒）。
  - 编辑（roleLevel≥1）：卡片式一项一卡（Enter 新增下一项、× 删除、自动编号、空白不保存）；富文本工具栏：6 色文字 swatches（#1f2733 #e74c5e #2bb673 #4f7cff #f5a623 #9b59f6）+5 色高亮（#fff3a0 #bff0a0 #ffc0d6 #c5d8ff #ffd9b0）+自定义 color picker；execCommand foreColor/hiliteColor(styleWithCSS)。
  - 附件：上传（图片≤10MB jpg/jpeg/png/gif/webp，文档≤100MB pdf/doc(x)/xls(x)/ppt(x)/txt/md/zip/7z/rar，accept 属性限定）；图片灯箱/文件 download；管理员可删（×）；超管可调保留期（⏱ 按钮 prompt 日期或 never，默认保留 3 天，'never'=永久）；上传中保留编辑草稿（重建后回填+提示保存）。
  - 长作业：详情内本学科列表（查看态右侧打勾；编辑态内容可改+截止日期可改+删除；保存时先 POST 新再 DELETE 旧——无 PATCH 接口，id 会变、打勾作废）；「＋长作业」面板（学科下拉/内容≤500 纯文本/截止日）。
  - 历史版本（编辑态）：GET 列表（时间/编辑人/预览）→「恢复此版本」confirm 后 POST restore。
  - 复制：纯文本「【学科】日期\n1. xxx」剪贴板（clipboard API+execCommand 兜底）。
  - 默认显示管理（roleLevel≥1）：设从今天起连续 1~60 天默认显示某天的备忘录（放长假用），PUT override；清除恢复默认规则（8 点前昨天/8 点后今天）；面板实时预览生效日期范围。
- **权限**：查看全员；编辑/历史/长作业增删改 roleLevel≥1；附件保留期 roleLevel≥2；打勾全员（按账号隔离）。
- **跳转**：stats.html；日历/课表带参进入本；footer→guide/changelog。

### 3.4 timetable.html —— 课程表（timetable.js + timetable-rules.js）

- **用途**：今日/全周课表查看、管理员编辑、超管换课、假期/调休提示。
- **API**（6 个）：GET /api/me；GET /api/timetable（返回 timetable(已派生)/baseTimetable/swaps/termWeek/appliedIds/skipped/todaySchoolDay）；PUT /api/timetable（{timetable: 整周} 或 {timetable:null} 恢复默认；响应可含 removedSwaps）；GET /api/holidays；POST /api/timetable/swaps（{a:{day,idx}, b:{day,idx}, mode:'perm'|'temp', week}；响应可含 conflict.warning）；DELETE /api/timetable/swaps/{id}。
- **WS**：timetable（重载+重渲染）、holidays（重载假期）。
- **内置**：DEFAULT_TIMETABLE（周一至周五完整时段数组，含早自习/课间/眼保健操/午餐午休/大课间/学习方法指导等）；学科配色 COLORS（语文#3b5bdb 数学#e8590c 英语#2b8a3e 物理#6741d9 化学#c92a2a 生物#0c8599 地理#1864ab 政治#a61e4d 历史#846358 艺术#c2255c 信息#1971c2 心理#0ca678 体育#d9480f，中性#495057）；ICONS 映射；MEMO_SUBJECTS 12 科可跳备忘录。
- **UI/交互**：
  - 今日视图：假期横幅（调休「按周X课表上课」/未设补周几时提示去后台/「今天放假」）；当前状态条（⏰此时+剩余分钟 / ⏭️下一节+多久后 / 无课；自习不算下一节课程）；时间轴行（课程带色左边条+图标、非课程灰行、selfstudy 单独底色、已过淡化、当前高亮红点）；课程名在 MEMO_SUBJECTS 内可点 → 新窗口 /memo.html?subject=；?d=1~5 预览某天（周末默认预览周五，模拟高亮）；30s setInterval 刷新高亮。
  - 全周视图：时间×周一~五网格；相同行合并（课程行需 5 天全有一致；非课程行仅连续有才合并——v2.35 修复）；今天列高亮（按 todaySchoolDay）；表头周X链接 → ?d=N。
  - 编辑面板（roleLevel≥1）：按天 tab；每行 开始/结束 time input、名称（≤30）、类型下拉（课程/自习/课间/午餐/大课间）、✕ 删行、＋添加时段（接上一行结束时间+40min）；保存前校验（非空、开始<结束）；基于 baseTimetable 编辑（防把换课固化）；「恢复默认」confirm 后 PUT null。
  - 换课面板（roleLevel≥2 仅超管）：网格选两个时段（lesson+noon 可选，break/activity 排除；中午行带 🍚 虚线框）；模式永久/仅一次（选周次下拉，当前周~后 6 周，需已设学期）；confirm→POST swaps；冲突提示（同对时段互相抵消警告）；当前换课列表（生效中/未生效+原因、抵消警告、删除按钮）。
- **本地兜底**：服务端未派生时前端用 TimetableRules.deriveForDisplay 补晚间安排（幂等检测 hasEvening）。
- **跳转**：课程→memo.html?subject=（新窗口）。

### 3.5 duty.html —— 值日表（内联脚本）

- **用途**：单双周值日表查看与编辑。
- **API**（5 个）：GET /api/me；POST /api/logout；GET /api/duty（{duty:{odd:{day:{jobs:[{t,w}]}},even}, dutyJobs[], termWeek, todaySchoolDay}）；PUT /api/duty（{duty:{odd:{1..5:{jobs}},even}}）；PUT /api/duty-jobs（{jobs:[str]}）。
- **WS**：duty（非编辑态重载）；60s interval 重渲染（跨天高亮）。
- **UI/交互**：顶部横幅（今天周几/调休/放假/周末 + 本学期第 N 周（单/双）+ 今日值日任务）；表格 5 行×单双周两列，今天所在交叉格高亮+「今天」角标，当前周列表头高亮；编辑态（hasPerm(me,'duty')，即管理员或 perms 含 duty）：每格分工行「任务(带 datalist 模板)+负责人」可增删；「🧹 分工模板」弹层（列表+删除×、添加≤12 字、保存 PUT duty-jobs）；保存/取消按钮。
- **权限**：查看全员；编辑 hasPerm('duty')。
- **跳转**：无专属。

### 3.6 funds.html —— 班费使用情况（funds.js）

- **用途**：班费收支公示（对全班公开），管理员可维护，含凭据图片。
- **API**（7 个）：GET /api/me；POST /api/logout；GET /api/funds（{records:[{id,date,type,amount,desc,by,created_at,attachments:[{id,name,size}]}], summary:{income,expense,balance}}）；POST /api/funds（{date,type:'income'|'expense',amount,desc}）；DELETE /api/funds/{id}；POST /api/funds/{id}/attachments（FormData 图片≤10MB，XHR 进度）；DELETE /api/funds/{rid}/attachments/{aid}；GET /api/funds/{id}/attachments/{aid}（图片/下载）。
- **WS**：funds（重载）。
- **UI/交互**：三汇总卡（累计收入/支出/余额，¥ 两位小数）；近 6 个月双柱图（收入绿/支出红渐变柱，柱下数字=当月净额，正绿负红）；添加表单（roleLevel≥1：日期默认今天/类型/金额/用途，回车提交）；记录表（日期/类型 tag/±金额着色/用途+🖼N/操作）；行「详情」展开：记录人+时间、凭据图片（灯箱放大、管理员×删图、虚线「＋上传凭据」）、管理员「删」整条（confirm，凭据一并删）。
- **权限**：查看全员；增删改 roleLevel≥1。
- **跳转**：无专属（入口在导航）。

### 3.7 finance.html —— 收支 · 赞助（finance.js）

- **用途**：平台运营收支（维护者个人账目）+ 收款码赞助。与班费页版式几乎相同但数据独立、权限更高。
- **API**（4 个）：GET /api/me；GET /api/finance；POST /api/finance（{date,type,amount,desc}）；DELETE /api/finance/{id}。
- **UI**：汇总卡×3、近 6 月柱状图（同 funds）、记录表（无凭据、无详情展开）、添加表单**仅 roleLevel≥2（超管）**；「💛 赞助支持」两张收款码卡（/qr/wechat.png、/qr/alipay.jpg）+说明「赞助对象为我个人，非班级」。
- **无 WS**。入口：仅 index.html 页脚链接（不在导航）。
- **跳转**：无。

### 3.8 vote.html —— 班级投票（内联脚本）

- **API**（5 个）：GET /api/me；GET /api/votes（{votes:[{id,title,options[],counts[],total,myChoice,closed,endsAt,anonymous,createdBy}]}）；POST /api/votes（{title,options[],endsAt,anonymous}）；POST /api/votes/{id}/ballot（{choice:index}，可改投）；DELETE /api/votes/{id}。
- **WS**：vote（重载）。
- **UI/交互**：投票卡列表（标题+已结束标、发起人·N 人已投·截止日；选项行带百分比进度条、我的选择高亮+✓、票数·百分比；未登录显示「请先登录后参与投票」空态）；点选项投票（closed 拦截 toast）；删除按钮 roleLevel≥1；「＋发起投票」面板（roleLevel≥1：标题≤100、选项 textarea 每行一个≥2、截止日可空=长期、匿名勾选）。
- **跳转**：无。

### 3.9 activities.html —— 活动接龙（内联脚本）

- **API**（8 个）：GET /api/me；GET /api/activities（{activities:[{id,title,desc,date,time,place,capacity,gender,deadline,closed,joined,count,people:[{name,note,me,userId}],creatorName,canManage}], myGender}）；POST /api/activities（{title,desc,date,time,place,capacity,gender}）；POST /api/activities/{id}/join；POST /api/activities/{id}/leave；POST /api/activities/{id}/close（结束/重新开放）；POST /api/activities/{id}/kick（{userId} 移出接龙）；DELETE /api/activities/{id}。
- **WS**：activities、dm（都触发 load）。
- **UI/交互**：顶部说明；未填性别提示条+「去『我的』填一下→」链接（/me.html）；活动卡（标题+已结束/限性别/人数 N/capacity（满员 hot 标）tag；时间🕐地点📍发起人👤截止⏳；说明；接龙人列表（自己高亮，canManage 可踢人×）；按钮：🙋一键接龙/取消接龙/已结束；canManage：结束↔重新开放、删除）；发起弹层（名称≤40、说明≤500、日期/时间/地点≤40、人数上限 0-200、性别 any/male/female）。
- **权限**：全员可发可接（服务端限性别）；管理=发起人或管理员（服务端 canManage）。
- **跳转**：/me.html。

### 3.10 messages.html —— 消息中心（留言墙+悄悄话合并，内联脚本 ~920 行，最大页面之一）

- **用途**：左栏会话列表（留言墙入口+好友+其他会话）/右栏内容区双栏；窄屏≤720px 两级视图（has-detail 类切换）。
- **API**（24 个 method+path，另有 DELETE /api/messages/{id} 从 admin 面板调用）：
  - 悄悄话：GET /api/messages（threads:[{thread,name,anonymous,preview,mine,unread}]）；POST /api/messages（{to,text,anonymous} 新会话，返回 thread）；GET /api/messages/thread/{thread}（{otherName,anonymous,blocked,blockedMe,canReveal,messages:[{id,text,links,mine,read,at}]}，进入即标已读）；POST /api/messages/thread/{thread}（{text} 回复，限流 2s/单向 200 条每天）；DELETE /api/messages/thread/{thread}（只删本侧，响应 purged 标记双方删完物理清除）；POST /api/messages/thread/{thread}/reveal（电教委员查看匿名发件人真名，仅内存记录 revealedNames，刷新失效）；POST /api/messages/{id}/report（{reason} 举报）；DELETE /api/messages/{id}（管理员删消息，从 admin 面板调用）；POST /api/messages/block（{thread,blocked} 拉黑/解除）；GET /api/messages/export?thread=（浏览器直接下载 JSON，Content-Disposition）；POST /api/messages/import（{thread,data}）；GET /api/messages/contacts（收件人下拉，过滤 blockedMe）；GET /api/messages/unread（common.js 红点）。
  - 好友：GET /api/friends（[{id,name,online,lastSeenAt}]，接口缺失时静默降级）；POST /api/friends（{userId} 加好友，无需对方同意）；DELETE /api/friends/{id}；GET /api/users/search?q=（姓名/昵称/学号/账号，240ms 防抖）；GET /api/users/{id}/profile（资料卡：name/position/position2/online/lastSeenAt/signature(隐藏位)/birthday(隐藏位)/self/isFriend/mutual）。
  - 留言墙：GET /api/wall（[{id,author,anonymous,content,links,created_at,device,mine}]）；POST /api/wall（{content≤500,anonymous,device:detectDevice()}，30s 限流）；DELETE /api/wall/{id}（本人或管理员）；GET /api/wall/{id}（post+replies+replyCount）；POST /api/wall/{id}/replies（{content≤500,anonymous}，20s 限流）；DELETE /api/wall/{id}/replies/{replyId}。
- **WS**：wall（墙/详情刷新）、dm（当前会话刷新或右下角通知卡+loadThreads；回声过滤 isEcho：同会话 5s 内前 40 字相同丢弃；自己 displayName 相同丢弃）；**重连回调**补拉 threads+当前视图。
- **路由**：hash 驱动视图：#wall / #post-{id} / #t-{thread} / #list；默认 #list（会话列表）；popstate 支持系统返回键；wall.html 302/replace 到 #wall。
- **UI/交互细节**：
  - 左栏：搜索框（输入即搜、结果行「加好友/已添加(点击取消)」按钮）；❓帮助按钮、✏️写悄悄话按钮；分组「好友」（按最后在线倒序、在线点、预览「我：xxx」、未读 badge）「其他会话」（匿名 🌫️）；空态带「❓怎么加好友」。
  - 写悄悄话模态：收件人下拉（contacts）、内容≤1000（支持链接卡片自动渲染 renderLinks）、匿名勾选（会话级全程匿名）。
  - 悄悄话视图：头部（返回、🌫️/👤名字、在线状态「🟢 在线/最后在线 X 前」、👁显示是谁（canReveal）、解除拉黑、「⋯」菜单：拉黑这个人/查看资料/导出聊天记录/导入聊天记录/🗑删除聊天记录）；气泡列表（自己右蓝渐变、对方左、时间+已读/未读、对方消息下「举报这条」→prompt 原因）；底部输入（Enter 发送 Shift+Enter 换行，blocked/blockedMe 禁用+提示文案）；输入区仅换会话重建（WS 刷新不冲掉草稿）。
  - 留言墙：发布面板（textarea≤500、匿名、30s 倒计时按钮禁用）；卡片列表（作者/匿名🕶️、时间、设备标签 💻/📱 os·browser、内容转义、链接卡片、删除按钮 mine||admin）；点卡进详情视图（完整+回复列表+回复输入区 20s 限流）。
  - 限流倒计时：startCooldown(key,sec,verb) 按钮禁用+提示「N 秒后可再发」，服务端报错含「秒」也启动倒计时。
  - 右下角通知：最多同时 3 卡、6s 自动消失、点击跳会话。
  - 资料卡模态：头像/名字（我）/职位/在线/好友关系、签名、生日（月 日）、未公开项灰显「未公开」。
  - 加好友教程模态：7 步说明；**首次进本页自动弹一次**（localStorage `cb2n-mc-help`）。
  - 请求时序保护：wallReqSeq 自增丢弃迟到响应；Failed to fetch 时 2s 自动重试一次。
- **权限**：全员；删除留言 mine||roleLevel≥1；reveal 仅电教委员（服务端给 canReveal）；导出/导入仅好友。
- **样式**：独立 css/msgcenter.css。

### 3.11 ai.html —— AI 助手（ai.js + md.js）

- **API**（3 个）：GET /api/me；GET /api/ai/status（{enabled,name,models:[{id,label,sub,isDefault}]}）；POST /api/ai/chat（**SSE 流式**，body:{message,messages(最近 10 条上下文),modelId}；data: {delta,mode:'replace'?} / {error} / [DONE]）。
- **UI/交互**：聊天窗口（用户右蓝渐变气泡纯文本；AI 左气泡，流式阶段纯文本+光标 ▌，结束后 renderMarkdown 渲染（加粗/斜体/删除线/行内码/围栏代码块/表格/标题/列表/引用/hr/链接协议白名单）；错误气泡红色；网络错误中文化 friendlyNetError；流中断保留已收内容+追加断因说明）；模型切换按钮+下拉菜单（单模型退化静态标签；选择存 localStorage `ai-model-<user>`，失效回默认模型）；助手名由后台配置（document.title/标题/页脚三处同步）；快捷提问 chips 4 个（总结作业/班级通知/今天值日/复习计划，≤640px 隐藏）；textarea（Enter 发送 Shift+Enter 换行）；清空聊天记录（confirm，localStorage `ai-history-<user>` 上限 200 条）；未启用/未登录态禁用输入并给文案。
- **权限**：登录可用；启用与模型由后台（电教委员）配置；每人每日限次服务端管。
- **跳转**：无。

### 3.12 weather.html —— 天气详情（weather.js）

- **API**（1 个）：GET /api/weather（可 ?refresh=1 强刷；返回 {ok,city,current:{temp,text,icon,feels,humidity,windDir,windSpeed},today:{min,max,precipProb,sunrise,sunset},hourly:[24],days:[7],updatedAt,stale}）。
- **UI**：实况面板（大图标/温度/城市/今日温差/刷新按钮/体感湿度风日出日落 chips/更新时间+stale 提示「外网连不上，这是最近一次成功数据」）；未来 24 小时条（窄屏内部横滚、宽屏 8 列网格）；未来 7 天列表（今天大卡）。错误态：提示+城市+重试按钮。数据源 Open-Meteo 服务端代理 10 分钟缓存。
- **权限**：全员（后台可整体关闭：详情页提示「功能已关闭」）。

### 3.13 me.html —— 我的（me.js）

- **API**（8 个）：GET /api/me；POST /api/logout；PUT /api/me/profile（{nickname,nicknameWall,nicknameDM}）；PUT /api/me/signature（{signature,showSignature,showBirthday}）；PUT /api/me/birthday（{birthday:'MM-DD'|''}）；PUT /api/me/gender（{gender:''|male|female}）；PUT /api/profile（{username} 改登录账号，改后需重新登录、其它设备下线）；POST /api/change-password（{oldPassword,newPassword}）。
- **UI 区块**（宽屏两列 me-grid-2，手机一列）：账号卡（头像首字/姓名/学号/职位+角色）；昵称区（≤20 字+留言墙开关+悄悄话开关；未填昵称自动关开关）；签名区（≤30 字+让好友看签名开关+让好友看生日开关，三样一起保存）；生日区（月/日两个下拉，日随月变、闰年 2-29 可填；保存/清除；仅月日不存年份）；性别区（下拉，仅活动接龙用）；修改账号区（当前账号只读+新账号 2~30 位小写字母数字下划线）；修改密码区（原密码/新密码≥6/确认）。
- **权限**：仅本人数据；未登录跳 login.html。

### 3.14 calendar.html —— 班级日历（内联脚本）

- **API**（5 个）：GET /api/me；GET /api/long-homeworks；GET /api/announcements；GET /api/countdown；GET /api/holidays。
- **WS**：longhw/announcement/countdown/holidays 任一 → 全量重拉重渲染。
- **UI/交互**：月历网格（周一起排，前后月补格淡化；今天描边高亮、周末红、放假日粉底）；每格事件标签最多 2 条（手机 1 条）+「+N 项」；图例（长作业截止/公告/倒计时/放假/调休）；上月/本月/今天导航；点格子→当天详情弹层（类型标签+全文+「📝 查看这天的备忘录」→ /memo.html?date=）；公告日期归一化 created_at。
- **跳转**：memo.html?date=。

### 3.15 stats.html —— 作业统计（stats.js）

- **API**（1 个）：GET /api/stats?days=7|30|0|-1（{range:{from,to}, stats:[{subject,items,days,edits,lastEditor,lastTime}]}）。
- **UI**：范围 tab（最近7天/30天(默认)/本学期全部/所有）；各科作业量条形图（条数降序、学科图标）；记录情况表（学科/布置天数/编辑次数/最近编辑人/最近时间）。入口：仅 memo.html 顶部「📊 统计」按钮（不在导航）。

### 3.16 admin.html —— 后台管理（admin.js，11 个标签页，最详细）

- **入口权限**：roleLevel≥1（管理员及以上）；<1 显示「权限不足」提示。未登录跳 login。
- **标签页与可见性矩阵**：
  | tab | 名称 | 可见 | 备注 |
  |---|---|---|---|
  | users | 用户管理 | 全部管理员 | 创建用户仅超管 |
  | notice | 公告管理 | 全部管理员 | |
  | home | 主页布局 | 仅 position==='电教委员' | |
  | weather | 天气 | 仅电教委员 | |
  | countdown | 倒计时 | 全部管理员 | |
  | term | 学期设置 | 仅超管（roleLevel≥2） | 支持 #term 锚点直达 |
  | holiday | 假期/调休 | 全部管理员 | |
  | push | 每日推送 | 仅超管 | 含自动备份面板 |
  | ai | AI 助手 | 仅电教委员 | |
  | dm | 悄悄话举报 | 仅电教委员 | |
  | logs | 操作日志 | 电教委员全功能；超管非电教=「维护中」；管理员=「权限不足」 | |
- **API 全清单（40+）**：
  - 用户：GET /api/admin/users（display_name/username/student_id/position/position2/role_level/first_login/gender/last_seen_at/last_seen_action/last_login_at）；POST /api/admin/create-user（{name,studentId}→账号=拼音首字母+学号、随机 8 位密码一次性显示）；POST /api/admin/reset-user（{userId}→清职位角色回首登态+新初始密码）；POST /api/admin/set-role（{userId,position,position2}）；POST /api/admin/set-gender（{userId,gender}，表格内下拉即改）；DELETE /api/admin/users/{id}（需输入账号二次确认）；GET /api/admin/positions（设权限用职位名额列表）；GET /api/position-limits；PUT /api/position-limits（{limits:{职位:number}}，仅电教委员；「我不是以上职位」不限不可改；名额不得小于已用）。
  - 公告：GET /api/announcements（管理列表含过期）；POST /api/announcements（{title≤100,content≤2000,expiresAt,level:normal|important|urgent}）；POST /api/announcements/{id}/attachments（逐个 FormData 上传，失败不影响公告）；DELETE /api/announcements/{id}。
  - 倒计时：GET /api/countdown；PUT /api/countdown（{enabled,items:[{label≤30,date}]}，最多 10 个）。
  - 主页布局：GET /api/home-layout；PUT /api/home-layout（{blocks}）。编辑器：拖把手排序（dragstart/over/insertBefore）、显示开关、内置块不可删、文字块（标题≤40/内容≤2000）、链接块（标题必填/url http(s) 校验/说明≤80）、缺失内置块「＋加回」面板、空块过滤不发送、保存后按服务端返回重绘。
  - 天气：GET /api/weather/settings；PUT /api/weather/settings（{city,enabled}，服务端查坐标；显示当前城市+坐标+开关）。
  - 学期：GET /api/term（academicYear/termStart/termEnd）；PUT /api/term。
  - 假期：GET /api/holidays；PUT /api/holidays（{holidays:[{date,name,type:'off'|'work',weekday}]}，textarea 每行「日期 名称 [#work周几]」前端解析）；POST /api/holidays/sync（{year} 国务院法定节假日+调休自动同步）；POST /api/holidays/preset（{year} 上海寒暑假校历导入，按日期覆盖不删自加项）；GET /api/holidays/presets（可选年份下拉）。
  - 推送：GET /api/push；PUT /api/push（{push:{enabled,url,time,format:text|markdown|feishu,method:POST|GET}}）；POST /api/push/test。备份：GET /api/backups（dir+列表）；POST /api/backups/run（立即备份，每日 0 点自动留 3 份）。
  - AI：GET /api/ai-chat（配置回显，key 不回显只给 hasKey/hasAstrbotKey）；PUT /api/ai-chat（{enabled,mode:'astrbot'|'openai',astrbotUrl,astrbotKey,systemPrompt≤2000,dailyLimit,context,ctxDays:7|30|90|180|365,assistantName≤20,models:[{id,label,model,baseUrl,apiKey,provider,isDefault}]}）；POST /api/ai/test（{card:当前卡片未保存内容} 单卡就地测试 / {modelId} 测已保存配置，最长 2 分钟）；GET /api/ai/context-preview（AI 实际收到的班级数据预览+errors）；GET /api/admin/ai-stats（{calls,inChars,outChars,total,inTok,outTok,tokCalls,byUser[],updatedAt,tokNote}，累计不随日限重置，token 有则精确注明覆盖率）；GET /api/admin/astrbot-sessions（total/ours/activeCount/stale 列表）；POST /api/admin/astrbot-sessions/clean（{ids} 两步确认，只删 memoapp- 前缀闲置会话）。模型卡片编辑器：一卡=显示名/模型ID/接口地址/API Key(留空=保留)/供应商(AstrBot 路由)/默认 radio（始终有勾选，删默认自动移交第一张）。
  - 悄悄话举报：GET /api/admin/dm-reports（[{id,fromName,toName,anonymous,reporter,reason,reportedAt,reportHandled,context:[{by,at,text,reportId}]}]）；POST /api/admin/dm-reports/{id}/done；DELETE /api/messages/{id}（删除被举报消息，双方不可见）。
  - 日志：GET /api/admin/logs?limit=300（中文表格：时间/操作人/操作(ACTION_NAMES 全量映射表见 admin.js 540-571 行，重写时须整表照搬)/对象/详情）；GET /api/admin/raw-logs?limit=5000（导出 TSV 带 BOM 下载 memo-logs-YYYY-MM-DD.txt）；GET /api/admin/syslog?lines=300（Nginx access.log 终端视图：仿 macOS 终端三色点、IP 蓝/时间灰/状态码按 4xx5xx 着色/UA 截 90 字）；PUT /api/admin/syslog（{path} 日志路径设置，留空恢复自动探测）。
- **其它**：每次保存类操作后电教委员自动刷新日志列表；创建/重置结果弹窗（账号+密码一次性显示+复制按钮）；所有模态点遮罩关闭。

### 3.17 download.html —— 桌面版下载（内联脚本）

- **API**（2 个）：GET /api/client-download（{info:{version,date,installerUrl,installerSize,installerCode,portableUrl,portableSize,portableCode,notes}, canEdit}，cache:'no-store'）；PUT /api/client-download（{info}，canEdit=电教委员）。
- **UI**：hero 介绍；双下载卡（安装版推荐/免安装版，外链新窗口 target=_blank rel=noopener，**不加 download 属性**；提取码条+一键复制（clipboard+execCommand 兜底，user-select:all）；未配置时按钮 aria-disabled）；当前版本行；更新说明列表；编辑面板（版本号/发布日期/两链接+大小+提取码/更新说明一行一条；保存后立即生效，客户端「检查更新」读同一数据）；安装步骤 3 步；SmartScreen 提示说明；6 条 FAQ（安装版 vs 免安装、系统要求 Win10/11 64 位、断网只读缓存、开机自启、改服务器地址、卸载）。

### 3.18 support.html —— 技术支持（内联脚本）

- **API**（3 个）：GET /api/me；GET /api/support（{profile}，失败用内置 DEFAULT_PROFILE 兜底）；PUT /api/support（{profile} 或 {profile:null} 恢复默认）。
- **UI**：展示视图（头像首字/姓名/职位徽章/一句话简介/联系方式卡网格（有 url 点击跳转、无 url 点击复制+「✓ 已复制」反馈）/个人介绍段落/擅长方向标签/项目实践卡）；编辑视图（仅超管 roleLevel≥2：基本信息 3 字段、联系方式行（图标/名称/内容/URL/提示，可增删）、介绍段落（textarea 可增删）、擅长每行一个、项目 4 字段；保存/取消/恢复默认）。

### 3.19 guide.html / changelog.html / intro.html / wall.html

- **guide.html**：纯静态（无任何 API/脚本，仅 nav.js）。「平台介绍与使用说明」：hero+目录（功能一览、一账号登录、二备忘录、三主页、四我的、五个人小工具、六后台管理、七换课、八班费、九桌面版、十关于）+卡片式功能说明。重写时作为静态内容迁移即可。
- **changelog.html**：纯静态更新日志，v2.37（当前）向下逐版本条目（h2+日期+tag-new 标记）。迁移时保留全部历史文案。
- **intro.html**：三重跳转壳（canonical + meta refresh + location.replace → /guide.html），保留 URL 因已外发。
- **wall.html**：location.replace('/messages.html#wall') 跳转壳（老书签兼容）。

---

## 4. richtext.js 与 timetable-rules.js

### richtext.js（UMD，window.RichText）
- **使用者**：memo.html（app.js 直接引用全部函数）、index.html（home.js 的「今日作业」用 rtLines，带未加载兜底）。
- **能力**：
  - 白名单常量：RT_OK_TAGS=[span,div,br]、RT_DROP_TAGS=[script,style,noscript,template,iframe,object,embed,svg,math]、RT_HEX/RT_RGB/RT_WORD 颜色正则。
  - `rtSafeStyle(str)`：style 仅留 color/background-color 且值过三个正则。
  - `rtClone(node,out)`：按白名单重建 DOM（未知标签脱壳保文字、DROP 整棵丢弃、注释删除）。
  - `sanitizeRich(html)`：DOMParser 惰性解析（不执行 script/不触发 img onerror）→重建→innerHTML；纯文本快速转义路径；异常回退纯文本。
  - `rtLines(html)`：→[{html,text}]；br/div 断行、div 重置样式链、嵌套 span 懒创建挂父层（保文字顺序与样式继承）、跨行样式链延续；空行过滤。**「行数=作业条数」是打勾下标口径的根基**。
  - `memoTextLines(html)`：纯文本行数组（计数/复制/统计用）。
- **重写要点**：净化口径必须与 server sanitize-html 一致；Vue 中渲染富文本仍要先过 sanitizeRich。

### timetable-rules.js（UMD，window.TimetableRules；服务端 Node 也 require 同一份）
- **使用者**：timetable.html（前端兜底派生）。
- **规则**：周一~四 17:00 后原行裁掉/截断，固定补「17:00-18:30 晚餐+休息(dinner)、18:30-20:00 晚自习(selfstudy)、20:00-20:10 课间休息(break)、20:10-21:30 晚自习」；周五 16:10 放学截断；名称含 早自习/晚自习/自习 → 归 selfstudy 类型；`deriveForDisplay(tt)` 纯函数幂等、只作用展示副本（baseTimetable 不动）；`dayEndTime(rows)` 算放学时间（客户端用）；hhmmToMin/minToHhmm 工具。
- **类型枚举**：lesson/selfstudy/break/noon/activity/dinner。

---

## 5. 样式概况

- **文件**：css/style.css（全局，~1130 行）+ css/msgcenter.css（消息中心双栏/通知/资料卡）+ 每页 `<style>` 页内样式（重写时对应到组件 scoped style）。
- **配色（CSS 变量，:root 浅色）**：--bg #eef2fb（body 叠两层 radial-gradient #e7edfb/#f6f3fd，background-attachment:fixed）、--card #fff、--primary #5b7cfa、--primary-deep #4364e8、--primary-soft #e9efff、--text #1f2733、--muted #6b7280、--border #e5e9f2、--danger #e74c5e、--ok #2bb673、--shadow / --shadow-lg、--radius 14px。强调渐变 linear-gradient(120deg, var(--primary), var(--primary-deep))，品牌渐变到 #8f6ff0。
- **深色（html[data-theme="dark"]）**：--bg #141824、--card #1e2534、--primary #7d99ff、--primary-soft #27314e、--text #e8ecf6、--muted #9aa5ba、--border #2b3448；大量组件有专门 dark 修正（输入 #1c2333、边框 #35405c 等）。
- **布局模式**：body flex column min-height 100vh；`.main` max-width 1080px 居中；`.panel` 卡片（narrow 480px / wide 780px / float 浮层）；`.header` grid 1fr auto 1fr sticky z-50；`.modal-backdrop` fixed 遮罩+blur(8px)、`.modal` max-height 88vh；index 门户 `.portal` flex（侧栏 240px + content max-width 880px）。
- **断点**：720px（style.css 通用移动档、messages 两级视图）、**880px（主页侧栏↔顶栏/抽屉切换点，nav.js MOBILE 常量）**、1024px（天气页双栏、宽屏网格）、640px（多处表单收窄/隐藏 chips）。
- **其它全局**：`[hidden]{display:none !important}`（防作者样式覆盖）；`.blob` 三个 fixed 径向光斑背景装饰（z-index:-1）；`.theme-toggle` 浮动圆钮；动画 fadeUp/fadeDown/popIn/blink/cardIn，`prefers-reduced-motion: reduce` 全局停用 infinite 动画；PWA：manifest.json、apple-touch-icon、theme-color #5b7cfa、sw.js。

---

## 6. 重写时最容易遗漏的功能点（备忘）

1. **打勾离线补传队列**（memo）：localStorage pending + 串行 flush + online 重试 + 提示条手动重试 + 恭喜弹窗「补问一次」时序兜底。
2. **未读红点全站机制**（common.js）：30s 轮询 + visibilitychange + WS 即时刷新 + MutationObserver 补动态节点，且必须用裸 fetch 而非 api()。
3. **匿名会话 reveal 只存内存**（messages）：刷新即失效、每次都要重新请求；举报→admin 面板闭环；删除会话「只删本侧/purged」语义与文案。
4. **限流三件套**：墙 30s、回复 20s、DM 2s/200 条每天（互相好友免限流）；前端倒计时与服务端报错双保险。
5. **长作业编辑=先 POST 再 DELETE**（无 PATCH，id 会变、打勾作废）；换课中午行（noon）可参与互换；同对时段抵消警告。
6. **附件保留期**：默认 3 天、超管 PATCH never/日期；上传时保留编辑草稿。
7. **admin 权限按「职位=电教委员」细分**（主页布局/天气/AI/举报/日志/职位名额），非纯 roleLevel；ACTION_NAMES 中文映射表必须整表迁移。
8. **微信浏览器横幅提示、设备识别（UA-CH+客户端桥）、图片灯箱、链接卡片（服务端拼 embed，前端只渲染）**。
9. **日历跳转 memo?date=、课程表跳转 memo?subject=、wall.html→messages#wall 老链接兼容**。
10. **sw.js 网络优先+no-cache 校验策略**（版本即时性）与 `?v=` 资源版本号寻址。
