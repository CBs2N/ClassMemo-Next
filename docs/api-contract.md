# 班级门户 API 契约（Rust / Axum 版）

> **契约版本：3.6.30**
> **实现语言：Rust + axum 0.8（后端 monorepo `crates/memo-server`）**
> **本文档对应的源码快照：** `crates/memo-server/src/**`、`crates/memo-core/src/**`
>
> 本文档是**对外契约**的唯一真相。每一条路由都能在 `crates/memo-server/src/routes/` 下
> 找到对应实现；每一条权限标注都来自源码里的 extractor
> （`RequireLevel<N>` / `RequirePerm<N>` / `RequireElecAdmin` / `RequireUser`），
> 不含推测。凡源码未定义的内容，一律在
> [§9 源码未定义 / 待确认条目](#9-源码未定义--待确认条目) 中列出。
>
> **示例约定：** 所有 URL 使用占位域名 `https://school.example.com`
> （或 `https://<你的服务器域名>`）。本文档不含任何真实服务器地址、IP、账号、密码或密钥。

---

## 目录

1. [基础约定](#1-基础约定)
2. [权限模型](#2-权限模型)
3. [中间件与安全策略](#3-中间件与安全策略)
4. [路由总览](#4-路由总览)
5. [接口明细](#5-接口明细)
6. [附件与上传规范](#6-附件与上传规范)
7. [并发与一致性：revision 乐观锁](#7-并发与一致性revision-乐观锁)
8. [实时通道：WebSocket](#8-实时通道websocket)
9. [源码未定义 / 待确认条目](#9-源码未定义--待确认条目)
10. [变更记录](#10-变更记录)

---

## 1. 基础约定

### 1.1 基础路径与部署形态

| 路径前缀 | 内容 | 鉴权 |
|---|---|---|
| `/api/*` | 业务 HTTP 接口 | 见 [§1.3](#13-鉴权方式) 登录门禁 |
| `/ws` | WebSocket 实时通道（HTTP Upgrade） | 不强制登录，但未登录连接收不到任何广播 |
| `/downloads/latest.json` | 旧版桌面客户端的更新检查文件（**非** `/api/` 前缀） | 无 |
| `/` 及其它 | 前端 SPA 静态资源；深链接（无扩展名的 GET）回退 `index.html` | 无 |

反向代理约定：

- 服务端通过 `X-Forwarded-Proto` 判断是否 HTTPS（**只取最右侧**的值，即离服务端最近一跳）。
- 走 HTTPS 时会话 Cookie 追加 `; Secure`。
- 同源校验使用 `Host` 头；反代把 Host 改写成 `域名:443` 时，端口会按 scheme 默认值归一后再比对。

### 1.2 请求与响应通用规则

- 请求体：`Content-Type: application/json`（业务写接口）。
  - JSON body 总体上限 **12 MB**（`DefaultBodyLimit::max(12MB)`）。
  - 上传接口各自把限额覆盖为更大的值（见 [§6](#6-附件与上传规范)）。
  - **空 body 视为 `{}`**，由各接口自己的字段校验给出更准确的错误文案。
  - body 解析失败 → `400 {"error":"请求参数格式错误：<serde 原因>"}`。
- 响应体：统一 `application/json; charset=utf-8`（文件下载接口除外）。
- 日期格式：`YYYY-MM-DD`（必须真实存在，`2026-02-31` 之类会被拒绝）。
- 时间格式：`HH:MM`（24 小时制）。
- 列表排序：多数列表按**自增 id** 排序（新数据在前），**不按时间字符串**排序
  （落盘时间戳是 `YYYY/M/D HH:mm:ss`，月日不补零，字符串比较会跨月排错）。

### 1.3 鉴权方式

**登录令牌通过 Cookie 携带，源码中没有 Header / Bearer 令牌方案。**

| 项 | 值 |
|---|---|
| Cookie 名 | `session` |
| 令牌生成 | 32 字节随机 → 64 位小写 hex（`crypto::gen_token`） |
| Cookie 属性 | `Path=/; HttpOnly; SameSite=Lax; Max-Age=<秒>`；HTTPS 时追加 `; Secure` |
| 会话时长 | 配置项 `session_days` 天，写入前夹到 `1..=3650` 天 |
| 服务端存储 | 会话表；过期会话在读取时顺手删除 |
| 令牌比对 | 常量时间比较（先按长度过滤，再 `constant_time_eq`） |
| 登出 | `POST /api/logout` 删除该 Cookie 对应的会话，并断开该用户的全部 WebSocket |

浏览器端：`fetch(..., {credentials: 'same-origin'})` 即可；非浏览器客户端（curl / 脚本 / 桌面端）
用 `Cookie: session=<token>` 手动携带。

#### 登录门禁（未登录时的行为）

```
路径不是 /api/ 前缀            → 放行（页面与静态资源）
路径在公开白名单内（6 条）    → 放行
其余 /api/* 且无有效会话      → 401
```

公开白名单（**恰好 6 条，不能增删**，源码常量 `middleware::PUBLIC_API`）：

```
/api/login
/api/logout
/api/me
/api/meta
/api/client-endpoint
/api/client-download
```

> `/api/me` 恒返回 `200`，未登录时 `user` 为 `null`（**不是 401**）——客户端靠它判断登录态。
> `/api/meta`、`/api/client-endpoint`、`/api/client-download` 允许登录前访问
> （桌面端需要在登录前检查更新、拉取服务端地址）。

### 1.4 统一响应包络

**成功响应没有统一外壳**，各接口按自己的形状返回。只有写接口习惯性地带 `ok: true`：

```json
{ "ok": true }
```

或

```json
{ "ok": true, "rev": 7, "revision": 123 }
```

读接口返回**裸对象**（例如 `GET /api/memo` 直接返回 `{date, memos, subjects, ...}`，
**没有** `ok` 包装）。对接时请勿假设存在统一外壳。

**失败响应统一形状：**

```json
{ "error": "<中文错误文案>" }
```

在部分场景下会追加附加字段（与 `error` 平级）：

| 附加字段 | 出现场景 |
|---|---|
| `needLogin: true` | 登录门禁拦截未登录的 `/api/*` 请求（401） |
| `maintenance: true` | `GET /api/admin/logs` 对非电教委员超管返回 503 |
| `conflict: true` | 乐观锁冲突（409），同时给出 `rev` 与 `revision` |
| `rev: <int>` | 409 时服务端**当前存储的版本号**，客户端应以此重试 |
| `revision: <int>` | 409 时的**全局游标**（用于判断数据是否整体变化） |
| `retryAfter: <秒>` | 429 限流，同时带 `Retry-After` 响应头 |

### 1.5 错误码与 HTTP 状态码对应表

| HTTP 状态码 | 触发条件 | 典型文案 |
|---|---|---|
| `200 OK` | 成功 | — |
| `304 Not Modified` | 只读 GET 带 `If-None-Match`，命中弱 ETag | 空 body |
| `400 Bad Request` | 参数缺失 / 格式错 / 取值非法 / 业务前置条件不满足 | `日期格式错误`、`学科无效`、`没有要修改的内容` |
| `401 Unauthorized` | 未登录（门禁）或登录失败 | `请先登录后再使用`、`账号或密码错误`、`原密码错误` |
| `403 Forbidden` | 已登录但权限不足 | `权限不足`、`权限不足：{功能}仅电教委员可访问`、`只能删除自己的留言` |
| `404 Not Found` | 目标不存在 | `公告不存在`、`用户不存在`、`文件已丢失` |
| `409 Conflict` | 乐观锁冲突 / 唯一性冲突 | `其他设备已更新了这条作业，请刷新后重试`、`账号 xxx 已被占用` |
| `413 Payload Too Large` | 上传体积超限 | `图片不能超过 10MB`、`上传内容过大` |
| `429 Too Many Requests` | 限流 | `发得太快了，请 30 秒后再试`、`失败次数过多，该账号已被暂时锁定，请 10 分钟后再试` |
| `500 Internal Server Error` | 内部错误 / 落盘失败 | `数据保存失败`、`私聊内容解密失败` |
| `502 Bad Gateway` | 调用第三方上游失败 | `同步失败：网络错误，请稍后再试`、`连不上上游：<原因>` |
| `503 Service Unavailable` | 功能被刻意关闭 | `私聊加密不可用：服务器缺少 DM 加密密钥，已暂停私聊写入`、`日志功能维护中，请稍后再试` |

**跨站请求被拒绝**（CSRF）返回 `403 {"error":"跨站请求被拒绝"}`——**不带** `needLogin`。

---

## 2. 权限模型

### 2.1 角色等级

等级由**职位决定**（主职位与第二职位取较高的那个），落库在用户的 `roleLevel` 字段：

| 等级 | 名称 | 典型职位 |
|---|---|---|
| `0` | 普通 | 我不是以上职位、劳动委员 |
| `1` | 管理员 | 班长、团支书、学习委员、生活委员、各科课代表 |
| `2` | 超管 | 班主任、电教委员 |

### 2.2 职位表（名额 / 等级 / 专项权限点）

| 职位 | 默认名额 | 等级 | 专项权限点 |
|---|---|---|---|
| 班主任 | 1 | 2 | — |
| 班长 | 2 | 1 | — |
| 团支书 | 1 | 1 | — |
| 电教委员 | 1 | 2 | — |
| 学习委员 | 1 | 1 | — |
| 劳动委员 | 1 | 0 | `duty` |
| 生活委员 | 1 | 1 | — |
| 语文 / 数学 / 英语 / 物理 / 化学 / 生物 / 地理 / 政治 / 历史 / 艺术 / 信息 / 心理 课代表 | 各 3 | 1 | — |
| 我不是以上职位 | 不限 | 0 | — |

名额可由 `PUT /api/position-limits` 覆盖（取值 1~999 的整数，且不得小于已占用人数）；
传回默认值等于恢复默认。**不限名额**的职位在响应里是 `null`（不是 0）。

### 2.3 专项权限点

| 权限点名 | 中文标签 | 来源 |
|---|---|---|
| `duty` | 值日表管理 | 劳动委员职位自带 |
| `manage_notices` | 公告发布 | 仅能由后台单独授予 |
| `manage_schedule` | 课表维护 | 仅能由后台单独授予 |
| `manage_client_settings` | 客户端下载配置 | 仅能由后台单独授予 |

- 权限点来自「职位自带」与「后台单独授予（`POST /api/admin/set-perms`）」的**并集**，
  读取时按白名单过滤，未知权限点一律丢弃。
- 授予的权限点会出现在用户对象的 `perms` 数组里。
- > 源码事实：只有 `duty` 真正参与了某个接口的准入判定（值日表写入接口用的是固定的
  > `RequirePerm<1>`）。其余三个权限点目前只影响 `perms` 字段的回显，
  > **不对应任何接口的放行条件**。详见 [§9](#9-源码未定义--待确认条目)。

### 2.4 守卫类型与判定规则

| 守卫 | 判定 | 未登录 | 权限不足 |
|---|---|---|---|
| `RequireUser` | 有有效会话即可 | 401 `未登录` | — |
| `RequireLevel<N>` | `roleLevel >= N` | 401 `未登录` | 403 `权限不足` |
| `RequirePerm<N>` | `roleLevel >= N` **或** 拥有 `duty` 权限点 | 401 `未登录` | 403 `权限不足` |
| `RequireElecAdmin` | **按职位**判定：主 / 第二职位含「电教委员」 | 401 `未登录` | 403 `权限不足：{功能名}仅电教委员可访问` |

> `RequireElecAdmin` **不看等级**：班主任同样是 level 2，但不能访问电教委员专属功能。
> 403 文案里的功能名由请求路径反查（见 `auth::feature_label_of`）。

### 2.5 本文档使用的权限标注

| 标注 | 含义 |
|---|---|
| **公开** | 在登录门禁白名单内，无需登录 |
| **登录** | 任意已登录用户 |
| **管理员+** | `RequireLevel<1>`（管理员及以上） |
| **超管** | `RequireLevel<2>`（超管） |
| **电教委员** | `RequireElecAdmin`（按职位） |
| **值日权限** | `RequirePerm<1>`：管理员及以上，**或**持 `duty` 权限点（劳动委员） |
| **发起人/管理员** | 业务内判定：资源发起人本人，或 `roleLevel >= 1` |

---

## 3. 中间件与安全策略

### 3.1 中间件顺序（外 → 内）

```
安全响应头 → body 上限(12MB) → 压缩 → 缓存策略 → CSRF → 登录门禁 → 路由
```

安全响应头在最外层，保证 401 / 403 / 500 也带全套安全头。

### 3.2 安全响应头

所有响应都会带上：

| 头 | 值 |
|---|---|
| `X-Content-Type-Options` | `nosniff` |
| `X-Frame-Options` | `SAMEORIGIN` |
| `Referrer-Policy` | `no-referrer` |
| `Permissions-Policy` | `camera=(), microphone=(), geolocation=()` |
| `Strict-Transport-Security` | `max-age=31536000` |
| `Content-Security-Policy` | `default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' https:; connect-src 'self' ws: wss: ipc: http://ipc.localhost https://ipc.localhost; frame-src https://music.163.com https://player.bilibili.com https://i.y.qq.com; object-src 'none'; base-uri 'self'; form-action 'self'` |

### 3.3 CSRF / 同源校验

- 只作用于 `/api/` 下的 **POST / PUT / PATCH / DELETE**（包含 `/api/login`
  ——登录同样能被跨站利用）。
- 取 `Origin`，没有则取 `Referer` 的 `scheme://host` 段。
- **两个头都没有 → 放行**（非浏览器客户端无法做 CSRF）。
- 主机名必须一致；端口按来源 scheme 的默认端口归一（https→443，其余→80）。
- 微信内置浏览器（UA 含 `MicroMessenger`，来源域名是 `servicewechat.com` /
  `weixin.qq.com` / `wx.qq.com` / `wechat.com`）放行。
- 不通过 → `403 {"error":"跨站请求被拒绝"}`。

### 3.4 缓存策略

| 路径 | `Cache-Control` |
|---|---|
| 以 `.html` 结尾或等于 `/` | `no-cache` |
| `/api/messages`、`/api/messages/*`、`/api/admin/dm-reports`、`/api/wall`（前缀匹配） | `no-store, no-cache, must-revalidate` + `Pragma: no-cache` |
| 只读 GET（带 `If-None-Match` 的接口） | 弱 ETag：`W/"<sha256 前 8 字节 hex>"`，命中回 `304` |
| 附件下载 | `private, max-age=86400` |
| 头像 | `public, max-age=31536000, immutable` |

### 3.5 限流

| 场景 | 限制 | 响应 |
|---|---|---|
| 登录失败 | **按账号**（不按 IP）：10 分钟窗口内 5 次失败 → 锁定 10 分钟；失败 n 次后须间隔 n×500ms | 429 + `Retry-After` + `retryAfter` |
| 留言墙主体 | 同一用户 30 秒一条 | 429 `发得太快了，请 30 秒后再试` |
| 留言墙回复 | 同一用户 20 秒一条 | 429 `回得太快了，请 20 秒后再试` |
| 悄悄话发送 | 同一会话 2 秒一条；每人每天 200 条。**互相加了好友则完全免限流** | 429 `发得太快了，缓一下` / `今天发的悄悄话太多了（上限 200 条）` |
| AI 对话 | 每人每天 `dailyLimit` 次（默认 20），跨天惰性重置 | 429 `今日次数已用完（每天 N 次），明天再来吧` |

---

## 4. 路由总览

共 **147 个 HTTP 路由** + **1 个 WebSocket 端点**。

| # | 方法 | 路径 | 权限 | 说明 |
|---|---|---|---|---|
| 1 | GET | `/downloads/latest.json` | 公开 | 旧客户端更新检查 |
| 2 | POST | `/api/login` | 公开 | 登录 |
| 3 | POST | `/api/logout` | 公开 | 登出 |
| 4 | GET | `/api/me` | 公开 | 当前用户（未登录返回 `user:null`） |
| 5 | POST | `/api/complete-setup` | 登录 | 首次设置：选职位 + 改密码 |
| 6 | GET | `/api/positions` | 登录 | 职位列表与名额 |
| 7 | GET | `/api/meta` | 公开 | 版本、学科表、班级标题 |
| 8 | POST | `/api/change-password` | 登录 | 改密码 |
| 9 | PUT | `/api/profile` | 登录 | 改账号名 |
| 10 | GET | `/api/today` | 登录 | 生效日期 |
| 11 | GET | `/api/sync` | 登录 | 全局游标 |
| 12 | GET | `/api/memo` | 登录 | 某天的作业 |
| 13 | POST | `/api/memo` | 管理员+ | 保存作业 |
| 14 | GET | `/api/memo-dates` | 登录 | 有作业的日期列表 |
| 15 | GET | `/api/memo-history` | 管理员+ | 撤销历史 |
| 16 | POST | `/api/memo-history/restore` | 管理员+ | 恢复历史版本 |
| 17 | GET | `/api/homework-done` | 登录 | 打勾状态 |
| 18 | POST | `/api/homework-done` | 登录 | 设置打勾 |
| 19 | GET | `/api/long-homeworks` | 登录 | 长作业列表 |
| 20 | POST | `/api/long-homeworks` | 管理员+ | 新增长作业 |
| 21 | PATCH | `/api/long-homeworks/{id}` | 管理员+ | 修改长作业 |
| 22 | DELETE | `/api/long-homeworks/{id}` | 管理员+ | 删除长作业 |
| 23 | GET | `/api/stats` | 登录 | 作业统计 |
| 24 | GET | `/api/greeting` | 登录 | 节日祝福 |
| 25 | GET | `/api/override` | 管理员+ | 「今日默认显示」覆盖状态 |
| 26 | PUT | `/api/override` | 管理员+ | 设置覆盖 |
| 27 | GET | `/api/dino/leaderboard` | 登录 | Dino 排行榜 |
| 28 | POST | `/api/dino/score` | 登录 | 提交成绩 |
| 29 | GET | `/api/announcements` | 登录 | 公告列表 |
| 30 | POST | `/api/announcements` | 超管 | 新建公告 |
| 31 | POST | `/api/announcements/seen` | 登录 | 标记已读 |
| 32 | DELETE | `/api/announcements/{id}` | 超管 | 删除公告 |
| 33 | POST | `/api/announcements/{id}/attachments` | 超管 | 上传公告附件 |
| 34 | GET | `/api/announcements/{id}/attachments/{attId}` | 登录 | 下载公告附件 |
| 35 | DELETE | `/api/announcements/{id}/attachments/{attId}` | 超管 | 删除公告附件 |
| 36 | GET | `/api/timetable` | 登录 | 课表（含换课、假期派生） |
| 37 | PUT | `/api/timetable` | 管理员+ | 保存课表 |
| 38 | POST | `/api/timetable/swaps` | 超管 | 新增换课 |
| 39 | DELETE | `/api/timetable/swaps/{id}` | 超管 | 删除换课 |
| 40 | GET | `/api/duty` | 登录 | 值日表 |
| 41 | PUT | `/api/duty` | 值日权限 | 保存值日表 |
| 42 | PUT | `/api/duty-jobs` | 值日权限 | 保存分工模板 |
| 43 | GET | `/api/holidays` | 登录 | 假期/调休表 |
| 44 | PUT | `/api/holidays` | 超管 | 保存假期表 |
| 45 | GET | `/api/holidays/presets` | 超管 | 校历预设列表 |
| 46 | POST | `/api/holidays/preset` | 超管 | 导入校历预设 |
| 47 | POST | `/api/holidays/sync` | 超管 | 从外部接口同步法定节假日 |
| 48 | GET | `/api/wall` | 登录 | 留言墙列表 |
| 49 | POST | `/api/wall` | 登录 | 发留言 |
| 50 | GET | `/api/wall/{id}` | 登录 | 留言详情 |
| 51 | DELETE | `/api/wall/{id}` | 本人或管理员+ | 删除留言 |
| 52 | POST | `/api/wall/{id}/replies` | 登录 | 回复留言 |
| 53 | DELETE | `/api/wall/{id}/replies/{replyId}` | 本人或管理员+ | 删除回复 |
| 54 | GET | `/api/messages/contacts` | 登录 | 联系人 |
| 55 | GET | `/api/messages` | 登录 | 会话列表 |
| 56 | POST | `/api/messages` | 登录 | 新开悄悄话 |
| 57 | GET | `/api/messages/unread` | 登录 | 未读数 |
| 58 | GET | `/api/messages/thread/{thread}` | 登录 | 会话详情 |
| 59 | POST | `/api/messages/thread/{thread}` | 登录 | 会话内回复 |
| 60 | POST | `/api/messages/thread/{thread}/reveal` | 电教委员 | 查匿名发件人真名 |
| 61 | DELETE | `/api/messages/thread/{thread}` | 登录 | 删除会话 |
| 62 | GET | `/api/messages/export` | 登录 | 导出会话（文件） |
| 63 | POST | `/api/messages/import` | 登录 | 导入会话 |
| 64 | POST | `/api/messages/block` | 登录 | 拉黑/解除拉黑 |
| 65 | POST | `/api/messages/{id}/report` | 登录 | 举报消息 |
| 66 | DELETE | `/api/messages/{id}` | 电教委员 | 删除被举报的消息 |
| 67 | GET | `/api/votes` | 登录 | 投票列表 |
| 68 | POST | `/api/votes` | 管理员+ | 发起投票 |
| 69 | POST | `/api/votes/{id}/ballot` | 登录 | 投票/改票 |
| 70 | DELETE | `/api/votes/{id}` | 管理员+ | 删除投票 |
| 71 | GET | `/api/finance` | 登录 | 赞助收支列表 |
| 72 | POST | `/api/finance` | 超管 | 新增收支 |
| 73 | DELETE | `/api/finance/{id}` | 超管 | 删除收支 |
| 74 | GET | `/api/funds` | 登录 | 班费列表 |
| 75 | POST | `/api/funds` | 管理员+ | 新增班费记录 |
| 76 | DELETE | `/api/funds/{id}` | 管理员+ | 删除班费记录 |
| 77 | POST | `/api/funds/{id}/attachments` | 管理员+ | 上传班费凭据 |
| 78 | GET | `/api/funds/{id}/attachments/{attId}` | 登录 | 下载班费凭据 |
| 79 | DELETE | `/api/funds/{id}/attachments/{attId}` | 管理员+ | 删除班费凭据 |
| 80 | GET | `/api/activities` | 登录 | 活动列表 |
| 81 | POST | `/api/activities` | 登录 | 发起活动 |
| 82 | POST | `/api/activities/{id}/join` | 登录 | 报名 |
| 83 | POST | `/api/activities/{id}/leave` | 登录 | 退出 |
| 84 | POST | `/api/activities/{id}/kick` | 发起人/管理员+ | 踢人 |
| 85 | POST | `/api/activities/{id}/close` | 发起人/管理员+ | 结束/重开 |
| 86 | DELETE | `/api/activities/{id}` | 发起人/管理员+ | 删除活动 |
| 87 | GET | `/api/friends` | 登录 | 好友列表 |
| 88 | POST | `/api/friends` | 登录 | 加好友 |
| 89 | DELETE | `/api/friends/{userId}` | 登录 | 删好友 |
| 90 | GET | `/api/users/search?q=` | 登录 | 搜索同学 |
| 91 | GET | `/api/users/{id}/profile` | 登录 | 同学资料 |
| 92 | GET | `/api/birthday` | 登录 | 今日生日与祝福 |
| 93 | POST | `/api/birthday/wish` | 登录 | 送祝福 |
| 94 | DELETE | `/api/birthday/wish` | 登录 | 撤回祝福 |
| 95 | PUT | `/api/me/gender` | 登录 | 改自己的性别 |
| 96 | PUT | `/api/me/birthday` | 登录 | 设置/清除生日 |
| 97 | PUT | `/api/me/signature` | 登录 | 个性签名与可见性 |
| 98 | PUT | `/api/me/profile` | 登录 | 昵称与昵称开关 |
| 99 | POST | `/api/me/avatar` | 登录 | 上传头像 |
| 100 | GET | `/api/avatar/{id}` | 登录 | 读取头像 |
| 101 | GET | `/api/admin/users` | 超管 | 用户列表 |
| 102 | POST | `/api/admin/reset-user` | 超管 | 重置账号 |
| 103 | POST | `/api/admin/create-user` | 超管 | 创建账号 |
| 104 | POST | `/api/admin/set-role` | 超管 | 设置职位 |
| 105 | POST | `/api/admin/set-perms` | 超管 | 设置专项权限点 |
| 106 | GET | `/api/admin/positions` | 超管 | 职位与名额 |
| 107 | POST | `/api/admin/set-gender` | 超管 | 改别人性别 |
| 108 | POST | `/api/admin/set-anon-code` | 电教委员 | 设置匿名代号 |
| 109 | GET | `/api/admin/logs` | 超管 | 操作日志（仅电教委员可用） |
| 110 | GET | `/api/admin/raw-logs` | 超管 | 原始操作日志（仅电教委员） |
| 111 | GET | `/api/admin/ai-stats` | 超管 | AI 用量统计（仅电教委员） |
| 112 | DELETE | `/api/admin/users/{id}` | 超管 | 删除账号 |
| 113 | GET | `/api/admin/dm-reports` | 电教委员 | 悄悄话举报列表 |
| 114 | POST | `/api/admin/dm-reports/{id}/done` | 电教委员 | 标记举报已处理 |
| 115 | GET | `/api/admin/syslog` | 超管 | 系统日志尾部（仅电教委员） |
| 116 | PUT | `/api/admin/syslog` | 超管 | 配置日志路径（仅电教委员） |
| 117 | GET | `/api/position-limits` | 电教委员 | 职位名额 |
| 118 | PUT | `/api/position-limits` | 电教委员 | 调整职位名额 |
| 119 | GET | `/api/ai/status` | 登录 | AI 开关与模型（不含密钥） |
| 120 | POST | `/api/ai/chat` | 登录 | AI 对话（SSE 流） |
| 121 | GET | `/api/ai-chat` | 电教委员 | 读取 AI 配置 |
| 122 | PUT | `/api/ai-chat` | 电教委员 | 保存 AI 配置 |
| 123 | POST | `/api/ai/test` | 电教委员 | 测试模型连通性 |
| 124 | GET | `/api/ai/context-preview` | 电教委员 | 预览注入的班级上下文 |
| 125 | GET | `/api/admin/astrbot-sessions` | 电教委员 | AstrBot 会话列表 |
| 126 | POST | `/api/admin/astrbot-sessions/clean` | 电教委员 | 清理 AstrBot 会话 |
| 127 | GET | `/api/countdown` | 登录 | 倒计时 |
| 128 | PUT | `/api/countdown` | 超管 | 保存倒计时 |
| 129 | GET | `/api/term` | 登录 | 学期设置 |
| 130 | PUT | `/api/term` | 超管 | 保存学期设置 |
| 131 | GET | `/api/home-layout` | 登录 | 主页布局 |
| 132 | PUT | `/api/home-layout` | 电教委员 | 保存主页布局 |
| 133 | GET | `/api/weather` | 登录 | 天气 |
| 134 | GET | `/api/weather/settings` | 登录 | 天气设置 |
| 135 | PUT | `/api/weather/settings` | 电教委员 | 保存天气设置 |
| 136 | GET | `/api/client-download` | 公开 | 客户端下载配置 |
| 137 | PUT | `/api/client-download` | 电教委员 | 保存客户端下载配置 |
| 138 | GET | `/api/client-endpoint` | 公开 | 服务端地址 |
| 139 | GET | `/api/push` | 超管 | 每日推送配置 |
| 140 | PUT | `/api/push` | 超管 | 保存每日推送配置 |
| 141 | POST | `/api/push/test` | 超管 | 试发推送 |
| 142 | GET | `/api/backups` | 超管 | 备份列表 |
| 143 | POST | `/api/backups/run` | 超管 | 立即备份 |
| 144 | POST | `/api/attachments` | 管理员+ | 上传作业附件 |
| 145 | GET | `/api/attachments/{date}/{subject}/{id}` | 登录 | 下载作业附件 |
| 146 | PATCH | `/api/attachments/{date}/{subject}/{id}` | 超管 | 调整附件到期时间 |
| 147 | DELETE | `/api/attachments/{date}/{subject}/{id}` | 超管 | 删除作业附件 |
| WS | GET | `/ws` | 免登录（未登录收不到广播） | 实时推送 |

---

## 5. 接口明细

### 5.1 认证与会话

#### `POST /api/login` — 登录

**权限：** 公开（走 CSRF 同源校验）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `username` | string | 是 | 账号，**自动转小写** |
| `password` | string | 是 | 明文密码（**不 trim**） |

**成功响应** `200`，同时下发
`Set-Cookie: session=<token>; Path=/; HttpOnly; SameSite=Lax; Max-Age=<秒>`（HTTPS 时含 `Secure`）

```json
{
  "ok": true,
  "firstLogin": true,
  "user": {
    "id": 12,
    "username": "stu01",
    "displayName": "张三",
    "studentId": "20260001",
    "roleLevel": 0,
    "position": "",
    "position2": "",
    "firstLogin": true,
    "gender": "",
    "nickname": "",
    "nicknameWall": false,
    "nicknameDM": false,
    "birthday": "",
    "signature": "",
    "avatar": "",
    "showSignature": true,
    "showBirthday": false,
    "anonCode": "",
    "perms": []
  }
}
```

> **用户对象（`PublicUser`）固定 19 个字段**，键名为 camelCase，是前后端硬约定。
> `avatar` 为 `/api/avatar/{id}?v={版本}` 或空串（没上传过头像）。

**错误**

| 状态码 | 文案 | 附加 |
|---|---|---|
| 400 | `请输入账号和密码` | |
| 401 | `账号或密码错误` | 未知账号与密码错误**文案一致**且耗时会拉平，防止枚举账号 |
| 429 | `失败次数过多，该账号已被暂时锁定，请 10 分钟后再试` | `retryAfter: 600` + `Retry-After: 600` |
| 429 | `尝试过于频繁，请 N 秒后再试` | `retryAfter` + `Retry-After` |

**副作用**：登录成功会更新用户的 `lastLoginAt`，并写一条 `login` 操作日志。

---

#### `POST /api/logout` — 登出

**权限：** 公开

**请求体：** 无

**成功响应** `200`，同时下发
`Set-Cookie: session=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0`（清除 Cookie）

```json
{ "ok": true }
```

**副作用**：删除服务端会话记录、断开该用户的全部 WebSocket 连接、写 `logout` 日志。

---

#### `GET /api/me` — 当前用户

**权限：** 公开（恒 200）

**成功响应**

```json
{ "user": { "id": 12, "username": "stu01", "...": "同 login 的 user 结构" } }
```

未登录时：

```json
{ "user": null }
```

**副作用**：距上次超过 30 分钟写一条 `access` 审计日志；超过 60 秒更新 `lastSeenAt`。

---

#### `POST /api/complete-setup` — 首次设置（选职位 + 改密码）

**权限：** 登录（且账号必须处于「待首次设置」状态）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `position` | string | 是 | 主职位，必须是合法职位名 |
| `position2` | string | 否 | 第二职位，不能与主职位相同 |
| `newPassword` | string | 是 | 6~72 位 |

**成功响应** `200`，下发新的会话 Cookie（旧会话全部作废）

```json
{ "ok": true, "user": { "...": "用户对象" } }
```

**错误**

| 状态码 | 文案 |
|---|---|
| 400 | `该账号已完成初始设置` |
| 400 | `新密码至少 6 位` / `密码过长` |
| 400 | `职位无效，请重新选择` |
| 400 | `两个职位不能选同一个` |
| 400 | `「劳动委员」已满（限额 1 人），请选择其他职位` |

> 名额判定与写入在**同一把写锁**内完成，避免并发把最后一个名额挤成 2 人。

---

#### `GET /api/positions` — 职位列表与名额

**权限：** 登录

**成功响应**

```json
{
  "positions": [
    { "position": "班主任", "limit": 1, "used": 1, "available": false },
    { "position": "我不是以上职位", "limit": null, "used": 12, "available": true }
  ]
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `position` | string | 职位名 |
| `limit` | int | null | 名额上限，`null` = 不限 |
| `used` | int | 已占用人数（主/第二职位都算，只算完成首次设置的人） |
| `available` | bool | 是否还能选 |

> 已完成初始设置的用户返回 `{"positions": []}`（不需要再选职位）。

---

#### `GET /api/meta` — 站点元信息

**权限：** 公开

**成功响应**

```json
{
  "version": "v3.6.30",
  "subjects": ["语文","数学","英语","物理","化学","生物","地理","政治","历史","艺术","信息","心理"],
  "classTitle": "我的班级"
}
```

> `subjects` 恒为 12 科，顺序固定。`classTitle` 为空串表示未自定义。

---

#### `POST /api/change-password` — 修改密码

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `oldPassword` | string | 是 | 原密码 |
| `newPassword` | string | 是 | 新密码，6~72 位 |

**成功响应** `200`，下发新会话 Cookie（**旧会话全部作废**）

```json
{ "ok": true }
```

**错误**：401 `原密码错误`；400 `新密码至少 6 位` / `密码过长`

---

#### `PUT /api/profile` — 修改账号名

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `username` | string | 是 | 新账号名，**自动转小写**；2~30 位小写字母/数字/下划线 |

**成功响应** `200`，下发新会话 Cookie

```json
{ "ok": true, "user": { "...": "用户对象" } }
```

**错误**：400 `账号名不能为空` / `账号名需为 2~30 位小写字母/数字/下划线` / `新账号与当前相同`；
409 `账号 {name} 已被占用`

---

### 5.2 备忘录与作业

#### `GET /api/today` — 生效日期

**权限：** 登录

**成功响应**

```json
{ "date": "2026-09-25", "isToday": true }
```

> 每天 **8:00 之前**显示「昨天」的备忘录，8:00 及之后显示当天。
> 若后台设置了「今日默认显示」覆盖（`overrideFrom`~`overrideTo` 区间内），返回被覆盖的日期。

---

#### `GET /api/sync` — 全局游标

**权限：** 登录

**成功响应**

```json
{ "revision": 1234 }
```

> `revision` 是**全局**游标：每个成功的写事务提交后 +1（见 [§7](#7-并发与一致性revision-乐观锁)）。

---

#### `GET /api/memo` — 某天的作业

**权限：** 登录

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `date` | string | 否 | `YYYY-MM-DD`；缺省取生效日期 |

**成功响应**

```json
{
  "date": "2026-09-25",
  "isToday": true,
  "isYesterday": false,
  "memos": {
    "语文": {
      "content": "<p>背古诗</p>",
      "last_editor": "李四",
      "last_edit_time": "2026/9/25 08:12:33",
      "attachments": [],
      "rev": 3
    }
  },
  "subjects": ["语文","数学","..."],
  "term": {
    "configured": true,
    "academicYear": "2026-2027",
    "start": "2026-09-01",
    "end": "2027-01-22",
    "totalDays": 144,
    "week": 4,
    "weekDay": 4,
    "dayNo": 25,
    "progress": 0.17
  },
  "overrideActive": false,
  "overrideDate": "",
  "overrideFrom": "",
  "overrideTo": "",
  "revision": 1234
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `memos` | object | **恒含 12 个学科键**（空科内容为空串），少一个键前端会渲染出空洞 |
| `memos[学科].rev` | int | 该条作业的**乐观锁版本号**，提交保存时回传 |
| `memos[学科].attachments` | array | 附件对象数组（见 [§6.4](#64-附件对象结构)） |
| `term.configured` | bool | 未配置学期时为 `false`，此时 `term` 只有这一个键 |
| `revision` | int | 全局游标 |

---

#### `POST /api/memo` — 保存作业

**权限：** 管理员+（`RequireLevel<1>`）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `date` | string | 是 | `YYYY-MM-DD` |
| `subject` | string | 是 | 必须属于 12 科之一 |
| `content` | string | 否 | 富文本；服务端做 HTML 消毒，纯空白归零为空串 |
| `rev` | int | **否** | 乐观锁版本号；**不带则不校验**（旧客户端兼容），带了就在写锁内比对 |

**成功响应**

```json
{ "ok": true, "rev": 4, "revision": 1235 }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `rev` | int | 保存后的该条作业版本号（新建为 1，已有则 +1） |
| `revision` | int | 保存后的全局游标 |

**错误**

| 状态码 | 文案 |
|---|---|
| 400 | `缺少日期或学科` / `日期格式错误` / `学科无效` |
| 409 | `其他设备已更新了这条作业，请刷新后重试`（附 `conflict:true`、`rev`、`revision`） |

**副作用**：写入一条 `edit_memo` 审计日志（`target = "日期/学科"`），并广播 `memo-update` 事件。
内容变化时把旧内容压入撤销历史（最多 10 版，最新在前）。

---

#### `GET /api/memo-dates` — 有作业的日期

**权限：** 登录

**成功响应**

```json
{ "dates": ["2026-09-25", "2026-09-24", "2026-09-23"] }
```

> 倒序（新的在前），已去重。

---

#### `GET /api/memo-history` — 撤销历史

**权限：** 管理员+

**查询参数**：`date`（必填）、`subject`（必填，须为合法学科）

**成功响应**

```json
{
  "history": [
    { "content": "<p>旧内容</p>", "editor": "李四", "time": "2026/9/25 08:00:00" }
  ]
}
```

**错误**：400 `参数错误`

---

#### `POST /api/memo-history/restore` — 恢复历史版本

**权限：** 管理员+

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `date` | string | 是 | `YYYY-MM-DD` |
| `subject` | string | 是 | 合法学科 |
| `index` | int | 是 | 历史数组下标，`< 0` 视为非法 |
| `rev` | int | 否 | 乐观锁版本号 |

**成功响应**

```json
{ "ok": true, "content": "<p>恢复后的内容</p>", "rev": 5, "revision": 1236 }
```

**错误**：400 `参数错误` / `历史版本不存在`；409 `其他设备已更新了这条作业，请刷新后重试`

---

#### `GET /api/homework-done` — 打勾状态

**权限：** 登录（只看自己的）

**查询参数**：`date`（必填，`YYYY-MM-DD`）

**成功响应**

```json
{
  "date": "2026-09-25",
  "subjects": { "语文": { "done": true, "items": [0, 2] } },
  "long": { "1758000000000": 1 }
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `subjects` | object | 学科 → `{done?: bool, items?: int[]}`；整科没打勾且无逐项记录时该键不出现 |
| `items` | int[] | 逐项序号，取值 0~499 |
| `long` | object | 长作业 id → `1`；**跨天聚合**（勾过一次就一直完成） |

**错误**：400 `日期格式应为 2026-09-25`

---

#### `POST /api/homework-done` — 设置打勾

**权限：** 登录（**只改自己的**，接口不接受 `userId`）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `date` | string | 是 | `YYYY-MM-DD`（只取前 10 字符） |
| `subject` | string | 二选一 | 学科名，≤20 字符 |
| `longId` | string | 二选一 | 长作业 id |
| `done` | bool | 否 | 是否完成；缺省表示「不修改整科打勾状态」 |
| `items` | int[] | 否 | 逐项序号，最多 200 项，每项 0~499 |

> `subject` 与 `longId` **至少给一个**，否则 400。

**成功响应**

```json
{ "ok": true, "date": "2026-09-25", "subjects": { "语文": { "done": true } }, "long": {} }
```

**错误**：400 `没有要修改的内容` / `学科名过长` / `日期格式应为 2026-09-25`

**副作用**：只向**该用户自己的其它设备**推送 `homework-done` 事件（不广播给全班）。

---

#### `GET /api/long-homeworks` — 长作业列表

**权限：** 登录

**成功响应**

```json
{
  "longHomeworks": [
    {
      "id": 1758000000000,
      "subject": "数学",
      "content": "完成必修一第三章",
      "due": "2026-10-01",
      "createdBy": "李四",
      "createdAt": "2026/9/25 08:00:00"
    }
  ]
}
```

> 只返回 `due >= 今天` 的条目，按 `due` 升序。

---

#### `POST /api/long-homeworks` — 新增长作业

**权限：** 管理员+

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `subject` | string | 是 | 合法学科 |
| `due` | string | 是 | `YYYY-MM-DD` |
| `content` | string | 是 | 最多 500 字符；为空报 400 |

**成功响应**

```json
{ "ok": true, "longHomework": { "id": 1758000000000, "...": "同上结构" } }
```

**错误**：400 `学科无效` / `截止日期格式错误` / `作业内容不能为空`

---

#### `PATCH /api/long-homeworks/{id}` — 修改长作业

**权限：** 管理员+

**路径参数**：`id`（int，毫秒时间戳）

**请求体**（只更新给出的字段；`subject` / `due` / `content` 至少给一个）

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `subject` | string | 否 | 合法学科 |
| `due` | string | 否 | `YYYY-MM-DD` |
| `content` | string | 否 | 最多 500 字符，不能为空串 |

**成功响应**：`{ "ok": true, "longHomework": { ... } }`

**错误**：400 `长作业 ID 无效` / `学科无效` / `截止日期格式错误` / `作业内容不能为空` /
`没有要修改的内容`；404 `长作业不存在`

---

#### `DELETE /api/long-homeworks/{id}` — 删除长作业

**权限：** 管理员+

**成功响应**：`{ "ok": true }`

> id 解析不出来时按「删不存在的」处理，仍返回 200。

---

#### `GET /api/stats` — 作业统计

**权限：** 登录

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `days` | int | 否 | `-1` = 全部；`0` = 本学期；`>0` = 最近 N 天 |

**成功响应**

```json
{
  "range": { "days": 0, "from": "2026-09-01", "to": "2026-09-25" },
  "stats": [
    {
      "subject": "语文",
      "days": 12,
      "items": 34,
      "chars": 860,
      "edits": 7,
      "lastEditor": "李四",
      "lastTime": "2026/9/25 08:12:33"
    }
  ]
}
```

> `stats` 恒含 12 科。`edits` 来自操作日志中 `action=edit_memo` 的条数。

---

#### `GET /api/greeting` — 节日祝福

**权限：** 登录

**成功响应**

```json
{ "text": "国庆快乐", "date": "2026-10-01" }
```

> 无节日时 `text` 为 `null`。长假靠假期数据（`type=off` 的当天条目）撑住整段假期。

---

#### `GET /api/override` — 覆盖显示状态

**权限：** 管理员+

**成功响应**（不在生效区间内时相关字段全部为空串 / 0）

```json
{
  "active": true,
  "from": "2026-09-25",
  "to": "2026-09-28",
  "days": 4,
  "overrideOn": "2026-09-25",
  "overrideMemoDate": "2026-09-20",
  "today": "2026-09-25"
}
```

---

#### `PUT /api/override` — 设置覆盖

**权限：** 管理员+

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `date` | string | 是 | 「要显示哪一天的作业」；**空串 = 清除覆盖** |
| `from` | string | 否 | 覆盖生效起始日；缺省为今天 |
| `to` | string | 否 | 覆盖生效结束日；缺省按 `days` 推算 |
| `days` | number | 否 | 只给 `from` 时用：含今天共 N 天，夹到 1~60 |

**成功响应**（清除时）

```json
{ "ok": true, "active": false }
```

**成功响应**（设置时）

```json
{ "ok": true, "active": true, "from": "2026-09-25", "to": "2026-09-28", "days": 4, "overrideMemoDate": "2026-09-20", "today": "2026-09-25" }
```

**错误**：400 `日期格式错误` / `结束日期不能早于开始日期` / `一次最多设置 60 天`

---

### 5.3 公告

#### `GET /api/announcements` — 公告列表

**权限：** 登录

**成功响应**

```json
{
  "announcements": [
    {
      "id": 3,
      "title": "运动会安排",
      "content": "<p>...</p>",
      "expiresAt": "2026-10-01",
      "level": "urgent",
      "createdBy": "李四",
      "created_at": "2026/9/25 08:00:00",
      "attachments": [],
      "active": true,
      "seen": false
    }
  ],
  "today": "2026-09-25"
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `level` | string | `urgent` / `important` / `normal`；非法值归一为 `normal` |
| `expiresAt` | string | `YYYY-MM-DD`，空串 = 永不过期 |
| `seen` | bool | 当前用户是否已标记已读 |
| `created_at` | string | **snake_case**（其余字段为 camelCase），格式 `YYYY/M/D HH:mm:ss` |

> **副作用**：读取时会**物理删除**已过期公告并清理其附件文件（过期判定用日期字符串比较）。

---

#### `POST /api/announcements` — 新建公告

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `title` | string | 是 | 非空 |
| `content` | string | 否 | |
| `expiresAt` | string | 否 | `YYYY-MM-DD`；非空时必须是合法日期 |
| `level` | string | 否 | `urgent` / `important` / `normal`；非法值归一为 `normal` |

**成功响应**

```json
{ "ok": true, "announcement": { "id": 3, "title": "...", "...": "公告对象" } }
```

**错误**：400 `标题不能为空` / `过期日期格式错误`

---

#### `POST /api/announcements/seen` — 标记已读

**权限：** 登录（只标记自己）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `ids` | int[] | 否 | 公告 id 数组，最多取前 200 个；不存在的 id 会被过滤 |

**成功响应**

```json
{ "ok": true, "seen": [1, 2, 3] }
```

> 每个用户最多保留 200 条已读记录。

---

#### `DELETE /api/announcements/{id}` — 删除公告

**权限：** 超管

**路径参数**：`id`（int）

**成功响应**：`{ "ok": true }`

**错误**：404 `公告不存在`

---

#### `POST /api/announcements/{id}/attachments` — 上传公告附件

**权限：** 超管

**请求体**：`multipart/form-data`，字段名 `file`

**成功响应**

```json
{ "ok": true, "attachment": { "...": "附件对象" } }
```

**错误**：404 `公告不存在`；
400 `不支持的文件类型（图片 jpg/png/gif/webp ≤10MB，文档/压缩包 ≤100MB）` /
`没有收到文件` / `文件内容与类型不符（...）`；
413 `图片不能超过 10MB` / `文档不能超过 100MB`

> 公告附件 `expiresAt` 恒为 `never`（永不过期）。

---

#### `GET /api/announcements/{id}/attachments/{attId}` — 下载公告附件

**权限：** 登录

**成功响应**：二进制流。

- 图片 `Content-Disposition: inline`，其它 `attachment`；
- `Content-Disposition` 同时带 `filename="download{ext}"` 与 RFC5987 的
  `filename*=UTF-8''{百分号编码}`；
- `Cache-Control: private, max-age=86400`。

**错误**：404 `附件不存在` / `文件已丢失`

---

#### `DELETE /api/announcements/{id}/attachments/{attId}` — 删除公告附件

**权限：** 超管

**成功响应**：`{ "ok": true }`

---

### 5.4 课程表 / 换课 / 值日 / 假期

#### `GET /api/timetable` — 课表

**权限：** 登录

**成功响应**

```json
{
  "timetable": {
    "1": [
      ["07:10", "07:50", "数学早自习", "selfstudy"],
      ["08:00", "08:45", "语文", "lesson"]
    ]
  },
  "baseTimetable": { "1": [["07:10","07:50","早自习：数学","lesson"]] },
  "swaps": [
    { "id": 1758000000000, "a": {"day":1,"idx":0}, "b": {"day":3,"idx":2}, "mode": "perm", "week": null, "by": "李四", "at": "2026/9/25 08:00:00", "note": "" }
  ],
  "appliedIds": [1758000000000],
  "skipped": [ { "id": 1758000000001, "swap": { "...": "换课对象" }, "reason": "未到指定周次" } ],
  "termWeek": 4,
  "makeup": { "2026-01-04": 3 },
  "today": "2026-09-25",
  "todaySchoolDay": { "dow": 5, "kind": "normal" },
  "rev": 7
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `timetable` | object | **展示层**课表：星期（1~5 的数字字符串）→ 时段数组 |
| 时段元素 | array | `[开始, 结束, 名称, 类型]` 四元组 |
| `type` | string | `lesson` / `break` / `noon` / `activity` / `selfstudy` / `dinner` |
| `baseTimetable` | object | 原始存储课表（未套换课与展示规则） |
| `swaps` | array | 换课记录 |
| `appliedIds` | int[] | 已生效的换课 id |
| `skipped` | array | 未生效的换课及原因 |
| `makeup` | object | 补课日 → 补的是周几（1~5） |
| `todaySchoolDay.dow` | int | `0` = 放假；1~5 = 上第几天的课 |
| `todaySchoolDay.kind` | string | `normal` / `makeup` / `off` |
| `rev` | int | 课表乐观锁版本号（提交保存时回传） |

**展示层规则（服务端现算，客户端可直接渲染）**

1. 换课先行；
2. 名称口语化（`早自习：数学` → `数学早自习`；`学习方法指导：体育` → `体育`）；
3. 中午拆段：横跨 `11:50`~`12:30` 的课拆成 `午餐 + 午休` / 本节课 / `课间`；
4. 晚间规则：周一~周四裁掉 17:00 之后的行并补 `晚餐 + 休息`、`晚自习`、`课间休息`；
   周五 16:10 放学。

---

#### `PUT /api/timetable` — 保存课表

**权限：** 管理员+

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `timetable` | object | 否 | 星期 → 时段数组；`null` 或缺省 = **恢复默认课表**（并清空换课） |
| `rev` | int | 否 | 乐观锁版本号；不带则不校验 |

**时段行格式**：`[开始, 结束, 名称, 类型]`

| 位置 | 类型 | 约束 |
|---|---|---|
| `[0]` | string | `HH:MM`，必须早于 `[1]` |
| `[1]` | string | `HH:MM` |
| `[2]` | string | 1~30 字 |
| `[3]` | string | `lesson` / `break` / `noon` / `activity` / `selfstudy` / `dinner` |

每天最多 80 个时段。

**成功响应**

```json
{ "ok": true, "removedSwaps": 0, "rev": 8, "revision": 1240 }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `removedSwaps` | int | 因课表结构变化而清理掉的失效换课条数 |
| `rev` | int | 保存后的课表版本号 |
| `revision` | int | 全局游标 |

**错误**

| 状态码 | 文案 |
|---|---|
| 400 | `课表格式错误` / `星期无效（仅 1~5）` / `周{d} 数据格式错误` / `周{d} 时段过多` / `时段格式错误` / `时间格式应为 HH:MM` / `开始时间需早于结束时间（{who}）` / `名称需为 1~30 字` / `类型无效` |
| 409 | `其他设备已更新了课表，请刷新后重试` |

---

#### `POST /api/timetable/swaps` — 新增换课

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `a` | object | 是 | `{day: 1~5, idx: 0~79}`，day/idx 也接受数字字符串 |
| `b` | object | 是 | 同上 |
| `mode` | string | 否 | `perm`（永久，默认）/ `temp`（仅指定周） |
| `week` | int | 否 | `temp` 模式下的学期周次 |
| `note` | string | 否 | ≤60 字符 |

**成功响应**

```json
{
  "ok": true,
  "swap": { "id": 1758000000000, "a": {"day":1,"idx":0}, "b": {"day":3,"idx":2}, "mode": "perm", "week": null, "by": "李四", "at": "2026/9/25 08:00:00", "note": "" },
  "swaps": [ "..." ]
}
```

若同一对时段已有其它换课，响应会额外带 `conflict`：

```json
{
  "conflict": {
    "id": 1758000000001,
    "mode": "perm",
    "week": null,
    "warning": "同一对时段已有一条换课（永久生效），两条同时生效会互相抵消、等于没换。若想把「仅生效一次」改成「永久」，请先删除那一条。"
  }
}
```

**错误**：400 `换课的时段无效` / `请先保存课表后再设置换课` /
`周{d} 的第 {n} 个时段不存在` / `这条换课已经存在`

---

#### `DELETE /api/timetable/swaps/{id}` — 删除换课

**权限：** 超管

**成功响应**

```json
{ "ok": true, "swaps": [] }
```

---

#### `GET /api/duty` — 值日表

**权限：** 登录

**成功响应**

```json
{
  "duty": {
    "odd": {
      "1": { "jobs": [ { "t": "擦黑板", "w": "张三" } ] },
      "2": { "jobs": [] }, "3": { "jobs": [] }, "4": { "jobs": [] }, "5": { "jobs": [] }
    },
    "even": { "1": { "jobs": [] }, "2": { "jobs": [] }, "3": { "jobs": [] }, "4": { "jobs": [] }, "5": { "jobs": [] } }
  },
  "dutyJobs": ["擦黑板", "扫地", "排桌椅", "倒垃圾", "关门窗"],
  "termWeek": 4,
  "todaySchoolDay": { "dow": 5, "kind": "normal" }
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `duty.odd` / `duty.even` | object | 单周 / 双周，恒含周一~周五 5 个键 |
| `jobs[].t` | string | 任务名，≤12 字符 |
| `jobs[].w` | string | 负责人，≤20 字符 |
| `dutyJobs` | array | 分工模板；未配置时返回默认 5 项 |

---

#### `PUT /api/duty` — 保存值日表

**权限：** 值日权限（管理员+，**或**持 `duty` 权限点的劳动委员）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `duty` | object | 是 | `{odd: {...}, even: {...}}`；值为 `null` = 清除 |

单元格格式：

```json
{ "jobs": [ { "t": "扫地", "w": "李四" } ] }
```

> 兼容旧格式：字符串数组（人名）或 `{people: "张三、李四"}` 会被自动拆成多条名为「值日」的分工。
> 每格最多 10 条分工。

**成功响应**

```json
{ "ok": true, "duty": { "odd": { "...": "同上结构" }, "even": { "...": "同上结构" } } }
```

**错误**：400 `格式错误`

---

#### `PUT /api/duty-jobs` — 保存分工模板

**权限：** 值日权限

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `jobs` | array | 否 | 字符串数组，每项 ≤12 字符，最多 20 项；空项被丢弃 |

**成功响应**

```json
{ "ok": true, "dutyJobs": ["擦黑板", "扫地"] }
```

---

#### `GET /api/holidays` — 假期表

**权限：** 登录

**成功响应**

```json
{
  "holidays": [
    { "date": "2026-01-01", "name": "元旦", "type": "off", "weekday": null },
    { "date": "2026-01-04", "name": "调休上课", "type": "work", "weekday": 3 }
  ]
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `type` | string | `off` 放假 / `work` 调休上课 |
| `weekday` | int | null | 补课日补的是周几（1~5）；仅 `work` 有 |

---

#### `PUT /api/holidays` — 保存假期表

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `holidays` | array | 是 | 最多 500 条 |

单条：`{date, name?, type?, weekday?}`（`type` 为 `work` 时才读 `weekday`）。
`name` 为空时按类型填「调休上课」/「假期」，否则截断到 30 字符。

**成功响应**

```json
{ "ok": true, "holidays": [ "..." ] }
```

**错误**：400 `格式错误` / `最多 500 条` / `日期格式错误：{date}`

---

#### `GET /api/holidays/presets` — 校历预设

**权限：** 超管

**成功响应**

```json
{ "presets": ["2025-2026学年", "2026-2027学年"] }
```

---

#### `POST /api/holidays/preset` — 导入校历预设

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `year` | string | 是 | 预设名，须与 `presets` 中的字符串完全一致 |

**成功响应**

```json
{ "ok": true, "added": 100, "total": 120 }
```

**错误**：400 `预设不存在`

> 与已有假期按日期合并（同日期覆盖），最多展开 400 天。

---

#### `POST /api/holidays/sync` — 同步法定节假日

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `year` | int | 是 | 2020~2100 |

**成功响应**

```json
{ "ok": true, "synced": 26, "total": 130 }
```

**错误**：400 `年份无效`；502 `同步失败：连接超时` /
`同步失败：网络错误，请稍后再试` / `同步失败：接口返回格式异常`

> 服务端请求第三方法定节假日数据源（源码常量 `HOLIDAY_API`，形如
> `https://<第三方节假日接口域名>/api/holiday/year/{年份}`），超时 10 秒。

---

### 5.5 留言墙

#### `GET /api/wall` — 留言列表

**权限：** 登录

**成功响应**

```json
{
  "messages": [
    {
      "id": 12,
      "content": "今天有雨",
      "anonymous": false,
      "author": "李四",
      "avatar": "/api/avatar/12?v=1758000000000",
      "anonCode": "",
      "mine": false,
      "created_at": "2026/9/25 08:00:00",
      "device": { "os": "Windows 10/11", "browser": "Chrome 141" },
      "links": [],
      "replyCount": 2
    }
  ]
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `author` | string | 匿名时为「匿名同学」或「匿名同学 {代号}」；**只有电教委员**看到「真实姓名（匿名）」 |
| `avatar` | string | 匿名时恒为空串 |
| `anonCode` | string | 匿名时为匿名代号，实名时为空串 |
| `device` | object | null | **设备信息只给本人看**；别人发的匿名留言看不到设备 |
| `links` | array | 正文里的链接识别结果，最多 3 个 |
| `links[].kind` | string | `audio` / `video` / `image` / `link` |
| `replyCount` | int | 回复数 |

---

#### `POST /api/wall` — 发留言

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `content` | string | 是 | ≤500 字符 |
| `anonymous` | bool | 否 | 默认 false |
| `device` | object | 否 | `{os?: string, browser?: string}`，只保留可见字符，每项 ≤48 字符；不传则按 UA 头猜 |

**成功响应**：`{ "ok": true }`

**错误**：400 `留言内容不能为空`；429 `发得太快了，请 30 秒后再试`

---

#### `GET /api/wall/{id}` — 留言详情

**权限：** 登录

**成功响应**

```json
{
  "post": { "...": "同列表单条结构" },
  "replies": [
    { "id": 33, "postId": 12, "content": "...", "anonymous": false, "author": "王五", "avatar": "...", "anonCode": "", "mine": false, "created_at": "2026/9/25 09:00:00", "device": null }
  ],
  "replyCount": 1
}
```

**错误**：404 `留言不存在`

---

#### `DELETE /api/wall/{id}` — 删除留言

**权限：** 本人 **或** 管理员+

**成功响应**：`{ "ok": true }`（留言不存在也返回 200）

**错误**：403 `只能删除自己的留言`

> 删除留言会**连带删除它的全部回复**。

---

#### `POST /api/wall/{id}/replies` — 回复留言

**权限：** 登录

**请求体**：同 `POST /api/wall`（`content` / `anonymous` / `device`）

**成功响应**

```json
{ "ok": true, "id": 33, "replyCount": 1 }
```

**错误**：404 `留言不存在`；400 `回复内容不能为空`；429 `回得太快了，请 20 秒后再试`

---

#### `DELETE /api/wall/{id}/replies/{replyId}` — 删除回复

**权限：** 本人 **或** 管理员+

**成功响应**：`{ "ok": true }`（回复不存在或不属于该留言也返回 200）

**错误**：403 `只能删除自己的回复`

---

### 5.6 悄悄话

> **会话 id（`thread`）** 是
> `HMAC-SHA256(会话密钥, "较小用户id-较大用户id|anon或real")` 的前 16 位十六进制。
> 它**不暴露对方 userId**，客户端不要试图解析它。
> 匿名属性**按会话**固定：一个会话要么全程匿名、要么全程实名。

#### `GET /api/messages/contacts` — 联系人

**权限：** 登录

**成功响应**

```json
{
  "users": [
    { "id": 13, "name": "王五", "avatar": "/api/avatar/13?v=...", "nickname": "", "position": "班长", "blocked": false, "blockedMe": false }
  ],
  "me": { "id": 12, "name": "张三" }
}
```

> 排除自己与未完成首次设置的账号；按学号排序（学号非数字的排最后）。
> `blocked` = 我拉黑了对方；`blockedMe` = 对方拉黑了我（不告诉是谁拉黑的）。

---

#### `GET /api/messages` — 会话列表

**权限：** 登录

**成功响应**

```json
{
  "threads": [
    {
      "thread": "0123456789abcdef",
      "name": "王五",
      "avatar": "/api/avatar/13?v=...",
      "anonymous": false,
      "mine": true,
      "preview": "明天的作业发了吗",
      "unread": 2,
      "at": "2026/9/25 09:00:00",
      "ts": 1758000000000
    }
  ],
  "unread": 2
}
```

> 新的会话在前。匿名会话对**收件人**显示「匿名同学」且不带头像。

---

#### `POST /api/messages` — 新开悄悄话

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `to` | int | 是 | 收件人 userId，不能是自己 |
| `text` | string | 是 | ≤1000 字符 |
| `anonymous` | bool | 否 | 是否匿名 |

**成功响应**

```json
{ "ok": true, "thread": "0123456789abcdef", "delivered": 1 }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `thread` | string | 会话 id，后续回复用它 |
| `delivered` | int | 本次推送到对方在线连接的成功条数（0 = 对方不在线） |

**错误**

| 状态码 | 文案 |
|---|---|
| 400 | `请选择收件人` / `内容不能为空` / `不能给自己发悄悄话` |
| 404 | `收件人不存在` |
| 403 | `你把对方拉黑了，先解除才能发` / `消息发送失败`（对方拉黑了我，不暴露原因） |
| 429 | `发得太快了，缓一下` / `今天发的悄悄话太多了（上限 200 条）` |
| 503 | `私聊加密不可用：服务器缺少 DM 加密密钥，已暂停私聊写入` |

---

#### `GET /api/messages/unread` — 未读数

**权限：** 登录

**成功响应**

```json
{ "unread": 3 }
```

---

#### `GET /api/messages/thread/{thread}` — 会话详情

**权限：** 登录

**成功响应**

```json
{
  "thread": "0123456789abcdef",
  "anonymous": false,
  "blocked": false,
  "blockedMe": false,
  "otherName": "王五",
  "otherAvatar": "/api/avatar/13?v=...",
  "canReveal": false,
  "messages": [
    { "id": 90, "mine": false, "text": "明天的作业发了吗", "at": "2026/9/25 09:00:00", "avatar": "/api/avatar/13?v=...", "read": true, "imported": false, "links": [] }
  ]
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `anonymous` | bool | 该会话是否匿名 |
| `blocked` | bool | 我拉黑了对方（发不出去） |
| `blockedMe` | bool | 对方拉黑了我 |
| `otherName` | string | 匿名会话恒为「匿名同学」 |
| `canReveal` | bool | 是否可以调用 `/reveal`（仅电教委员 + 别人匿名发给我的会话） |
| `messages[].imported` | bool | 是否是导入的历史消息 |
| `messages[].links` | array | 链接识别结果，最多 3 个 |

**副作用**：读取时把自己收到的未读消息标记为已读（**先取快照再标记**，所以本次响应里它们仍显示未读）。

**错误**：404 `会话不存在`

---

#### `POST /api/messages/thread/{thread}` — 会话内回复

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `text` | string | 是 | ≤1000 字符 |

> **匿名属性跟随会话**，不接受客户端改写。

**成功响应**：同 `POST /api/messages`（`ok` / `thread` / `delivered`）

**错误**：400 `内容不能为空`；404 `会话不存在` / `对方账号已注销`；
403 / 429 / 503 同上

---

#### `POST /api/messages/thread/{thread}/reveal` — 查匿名发件人真名

**权限：** **电教委员**（按职位判定），且只能查**别人匿名发给我的**会话

**请求体：** 无

**成功响应**

```json
{ "ok": true, "name": "王五（匿名）" }
```

**错误**：403 `权限不足` / `只能查匿名发给你的会话`；
400 `这不是匿名会话`；404 `会话不存在` / `对方账号已注销`

---

#### `DELETE /api/messages/thread/{thread}` — 删除会话

**权限：** 登录

**成功响应**

```json
{ "ok": true, "removed": 12, "purged": false, "purgedCount": 0, "remaining": 0 }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `removed` | int | 对我隐藏的消息条数 |
| `purged` | bool | 是否发生了物理清除 |
| `purgedCount` | int | 双方都删过而被物理删除的条数 |
| `remaining` | int | 删除后我仍可见的条数 |

> 默认只对我隐藏（消息级 `deletedBy`）；**双方都删过**的才物理删除。

**错误**：404 `会话不存在`

---

#### `GET /api/messages/export` — 导出会话

**权限：** 登录

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `thread` | string | 是 | 会话 id |

**成功响应** `200`，`Content-Type: application/json; charset=utf-8`，
`Content-Disposition: attachment; filename="chat-{thread}.json"`（文件名只保留 ASCII）

```json
{
  "app": "班级在线平台",
  "version": 1,
  "exportedAt": "2026/9/25 09:00:00",
  "thread": "0123456789abcdef",
  "withName": "王五",
  "messages": [ { "mine": false, "text": "明天的作业发了吗", "at": "2026/9/25 09:00:00" } ]
}
```

> 匿名会话对收件人导出成「匿名同学」，真名不进导出文件。已删除（对我隐藏）的消息不导出。

**错误**：404 `会话不存在`

---

#### `POST /api/messages/import` — 导入会话

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `thread` | string | 是 | 会话 id（必须是自己参与的会话） |
| `data` | object | string | 是 | 导出文件的内容；接受对象，也接受 **JSON 字符串**（浏览器 `FileReader` 读出来是字符串） |

```json
{ "thread": "0123456789abcdef", "data": { "messages": [ { "mine": true, "text": "...", "at": "2026/9/20 20:00:00" } ] } }
```

**成功响应**

```json
{ "ok": true, "added": 10, "skipped": 2, "skippedForeign": 1, "total": 30 }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `added` | int | 实际导入条数（最多 2000） |
| `skipped` | int | 跳过条数（含重复与对方消息） |
| `skippedForeign` | int | 其中「对方的消息」条数（**只允许导入自己发的**） |
| `total` | int | 该会话现有总条数 |

**错误**：403 `只能导入你参与的会话`；400 `文件里没有可导入的消息`；
404 `对方账号已注销`；503 `私聊加密不可用：...`

> 去重键 = 文本 + 时间戳完全相同。导入的历史消息一律标记为**已读**，
> 且 `ts` 还原为文件里的时间（否则当天的 2000 条会占满当日配额）。

---

#### `POST /api/messages/block` — 拉黑 / 解除拉黑

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 二选一 | 目标用户；不能是自己 |
| `thread` | string | 二选一 | 会话 id（服务端据此推导对方，无需知道 userId） |
| `blocked` | bool | 否 | `true` = 拉黑，`false`/缺省 = 解除 |

**成功响应**

```json
{ "ok": true, "blocked": [13, 14] }
```

**错误**：400 `参数不对`

---

#### `POST /api/messages/{id}/report` — 举报消息

**权限：** 登录（只能举报自己参与的会话里的**对方**消息）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `reason` | string | 否 | ≤200 字符 |

**成功响应**

```json
{ "ok": true }
```

重复举报已举报过的消息时：

```json
{ "ok": true, "already": true }
```

**错误**：404 `消息不存在`；403 `只能举报你参与的会话`；400 `不能举报自己发的消息`

> 举报原因会被加密存储，操作日志里**不写原因内容**。

---

#### `DELETE /api/messages/{id}` — 删除被举报的悄悄话

**权限：** 电教委员（按职位判定）

**成功响应**：`{ "ok": true }`

**错误**：404 `消息不存在`；403 `只能删除被举报过的消息`

> **没有「查看全部私信」的接口**——只有被举报的那条才会提交给电教委员。

---

### 5.7 投票

#### `GET /api/votes` — 投票列表

**权限：** 登录

**成功响应**

```json
{
  "votes": [
    {
      "id": 2,
      "title": "去哪儿春游",
      "options": ["苏州", "杭州"],
      "counts": [3, 5],
      "total": 8,
      "endsAt": "2026-04-01",
      "anonymous": false,
      "createdBy": "李四",
      "created_at": "2026/9/25 08:00:00",
      "voters": ["王五"],
      "myChoice": 1,
      "closed": false
    }
  ]
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `counts` | int[] | 各选项票数，长度与 `options` 相同 |
| `total` | int | 总票数 |
| `voters` | string[] | 投票人姓名；**匿名投票恒为空数组** |
| `myChoice` | int | null | 当前用户的选择（选项下标） |
| `closed` | bool | `endsAt` 已过期 |

---

#### `POST /api/votes` — 发起投票

**权限：** 管理员+

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `title` | string | 是 | ≤100 字符 |
| `options` | array | 是 | 字符串数组；**2~20 个**，每项 ≤60 字符（空项被丢弃） |
| `endsAt` | string | 否 | `YYYY-MM-DD`；非法则视为空串（永不过期） |
| `anonymous` | bool | 否 | 匿名投票 |

**成功响应**

```json
{ "ok": true, "vote": { "id": 2, "title": "...", "options": ["..."], "ballots": [], "anonymous": false, "endsAt": "2026-04-01", "createdBy": "李四", "created_at": "2026/9/25 08:00:00" } }
```

**错误**：400 `标题不能为空` / `至少需要 2 个选项` / `最多 20 个选项`

---

#### `POST /api/votes/{id}/ballot` — 投票 / 改票

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `choice` | int | 是 | 选项**下标**（0 起）；只接受整数（`1.9` 不会被静默截断成 1） |

**成功响应**：`{ "ok": true }`

**错误**：404 `投票不存在`；400 `投票已结束` / `选项无效`

> 一人一票，可改票。

---

#### `DELETE /api/votes/{id}` — 删除投票

**权限：** 管理员+

**成功响应**：`{ "ok": true }`

---

### 5.8 班费与收支

> 两本独立的账：**`finances`**（赞助收支，仅超管可改）与
> **`funds`**（班费，管理员以上可改，可挂凭据图片）。

#### `GET /api/finance` — 赞助收支列表

响应中的 `donationCodes` 数组只列出站点 `qr/` 目录中实际存在的 `wechat.png` 和 `alipay.jpg`。空数组表示隐藏赞助区。

**权限：** 登录

**成功响应**

```json
{
  "records": [
    { "id": 1, "date": "2026-09-01", "type": "income", "amount": 100.0, "desc": "赞助", "by": "李四", "created_at": "2026/9/25 08:00:00" }
  ],
  "summary": { "income": 100.0, "expense": 0.0, "balance": 100.0 }
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `type` | string | `income` / `expense` |
| `amount` | number | 金额，保留两位小数 |
| `by` | string | 记录人 |

---

#### `POST /api/finance` — 新增收支

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `date` | string | 是 | `YYYY-MM-DD`（真实日期） |
| `type` | string | 是 | `income` / `expense` |
| `amount` | number | 是 | **正数**，保留两位小数 |
| `desc` | string | 否 | ≤200 字符 |

**成功响应**

```json
{ "ok": true, "record": { "id": 2, "date": "...", "type": "income", "amount": 50.0, "desc": "...", "by": "李四", "created_at": "..." } }
```

**错误**：400 `日期格式错误` / `类型无效` / `金额需为正数` / `金额过大`

---

#### `DELETE /api/finance/{id}` — 删除收支

**权限：** 超管

**成功响应**：`{ "ok": true }`

**错误**：404 `记录不存在`

---

#### `GET /api/funds` — 班费列表

**权限：** 登录

**成功响应**

```json
{
  "records": [
    { "id": 1, "date": "2026-09-01", "type": "expense", "amount": 30.5, "desc": "打印资料", "by": "李四", "created_at": "2026/9/25 08:00:00", "attachments": [] }
  ],
  "summary": { "income": 200.0, "expense": 30.5, "balance": 169.5 }
}
```

---

#### `POST /api/funds` — 新增班费记录

**权限：** 管理员+

**请求体**：同 `POST /api/finance`（`date` / `type` / `amount` / `desc`）

**成功响应**

```json
{ "ok": true, "record": { "id": 2, "...": "班费记录" } }
```

---

#### `DELETE /api/funds/{id}` — 删除班费记录

**权限：** 管理员+

**成功响应**：`{ "ok": true }`

**错误**：404 `记录不存在`

---

#### `POST /api/funds/{id}/attachments` — 上传班费凭据

**权限：** 管理员+

**请求体**：`multipart/form-data`，字段名 `file`

**限制**：**仅支持图片**（jpg / jpeg / png / gif / webp），≤10MB。

**成功响应**

```json
{ "ok": true, "attachment": { "...": "附件对象" } }
```

**错误**：404 `记录不存在`；400 `不支持的文件类型` /
`班费凭据仅支持图片（jpg/png/gif/webp）` / `没有收到文件` /
`文件内容与类型不符（...）`；413 `图片不能超过 10MB`

> 凭据是财务凭证，`expiresAt` 恒为 `never`。

---

#### `GET /api/funds/{id}/attachments/{attId}` — 下载班费凭据

**权限：** 登录

**成功响应**：二进制流，
`Content-Disposition: inline; filename="img{ext}"; filename*=UTF-8''{编码}`，
`Cache-Control: private, max-age=86400`。

**错误**：404 `图片不存在` / `文件已丢失`

---

#### `DELETE /api/funds/{id}/attachments/{attId}` — 删除班费凭据

**权限：** 管理员+

**成功响应**：`{ "ok": true }`

---

### 5.9 活动接龙

#### `GET /api/activities` — 活动列表

**权限：** 登录

**成功响应**

```json
{
  "myGender": "male",
  "activities": [
    {
      "id": 1,
      "title": "篮球赛",
      "desc": "来打球",
      "place": "操场",
      "date": "2026-09-27",
      "time": "15:00",
      "deadline": "2026-09-26",
      "capacity": 20,
      "gender": "any",
      "creatorName": "李四",
      "canManage": true,
      "closed": false,
      "count": 3,
      "joined": true,
      "myNote": "带个球",
      "people": [ { "name": "王五", "note": "", "at": "2026/9/25 09:00:00", "me": false } ],
      "ts": 1758000000000,
      "created_at": "2026/9/25 08:00:00"
    }
  ]
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `capacity` | int | 名额；`0` = 不限；上限 200 |
| `gender` | string | `any` / `male` / `female`；老数据的空串等价于 `any` |
| `canManage` | bool | 当前用户能否管理（发起人本人或管理员+） |
| `people[].userId` | int | **只有能管理者才下发**（踢人需要） |
| `desc` | string | 纯文本（读取时统一剥 HTML 标签） |

---

#### `POST /api/activities` — 发起活动

**权限：** 登录（任何人都能发起）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `title` | string | 是 | ≤40 字符 |
| `desc` | string | 否 | ≤500 字符，剥 HTML 标签 |
| `place` | string | 否 | ≤40 字符 |
| `date` | string | 否 | `YYYY-MM-DD`；非法则当没填 |
| `time` | string | 否 | `H:MM` 或 `HH:MM`；非法则当没填 |
| `deadline` | string | 否 | `YYYY-MM-DD`；非法则当没填 |
| `capacity` | number | 否 | `0` = 不限；上限 200；非法按 0 处理 |
| `gender` | string | 否 | `any` / `male` / `female`；其它值按 `any` 处理 |

**成功响应**

```json
{ "ok": true, "id": 1 }
```

**错误**：400 `请填活动名称` / `你自己不符合这个性别限制` /
`请先在「我的」里填一下性别，再发起限性别的活动`

---

#### `POST /api/activities/{id}/join` — 报名

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `note` | string | 否 | ≤20 字符 |

**成功响应**

```json
{ "ok": true }
```

已报名过时：

```json
{ "ok": true, "already": true }
```

**错误**：404 `活动不存在`；400 `这个活动已经结束了` / `名额满了（N 人）` /
`这个活动限性别，请先在「我的」里填一下性别`；
403 `这个活动仅限男生` / `这个活动仅限女生`

---

#### `POST /api/activities/{id}/leave` — 退出

**权限：** 登录

**成功响应**：`{ "ok": true }`

**错误**：404 `活动不存在`

---

#### `POST /api/activities/{id}/kick` — 踢人

**权限：** 发起人本人 **或** 管理员+

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 否 | 要踢出的人；不传则谁都不动 |

**成功响应**：`{ "ok": true }`

**错误**：404 `活动不存在`；403 `只有发起人或管理员能操作`

---

#### `POST /api/activities/{id}/close` — 结束 / 重开

**权限：** 发起人本人 **或** 管理员+

**成功响应**

```json
{ "ok": true, "closed": true }
```

> 这是**切换**语义：已结束的可以重新打开。

**错误**：404 `活动不存在`；403 `只有发起人或管理员能操作`

---

#### `DELETE /api/activities/{id}` — 删除活动

**权限：** 发起人本人 **或** 管理员+

**成功响应**：`{ "ok": true }`

**错误**：404 `活动不存在`；403 `只有发起人或管理员能删除`

---

### 5.10 好友与个人资料

#### `GET /api/friends` — 好友列表

**权限：** 登录

**成功响应**

```json
{
  "friends": [
    { "id": 13, "name": "王五", "avatar": "/api/avatar/13?v=...", "position": "班长", "nickname": "", "online": true, "lastSeenAt": "2026/9/25 09:00:00", "mutual": true, "blockedMe": false }
  ],
  "requests": []
}
```

> `requests` 是为「好友申请」预留的位置，**当前恒为空数组**。
> 好友是**单向**的；只有 `mutual`（互相都加了）才免悄悄话限流。

---

#### `POST /api/friends` — 加好友

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 是 | 目标用户；不能是自己 |

**成功响应**

```json
{ "ok": true, "friends": [13, 14], "mutual": true }
```

> 幂等：加过了再点一次也返回 200。

**错误**：400 `参数不对` / `该账号还没完成首次设置`；404 `用户不存在`

---

#### `DELETE /api/friends/{userId}` — 删好友

**权限：** 登录

**成功响应**

```json
{ "ok": true, "friends": [14] }
```

> 幂等：本来就不是好友也返回 200。

---

#### `GET /api/users/search?q=` — 搜索同学

**权限：** 登录

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `q` | string | 否 | 关键字，≤40 字符；匹配姓名 / 昵称 / 账号 / 学号（大小写不敏感）；最多返回 20 条 |

**成功响应**

```json
{
  "users": [
    { "id": 13, "name": "王五", "avatar": "/api/avatar/13?v=...", "nickname": "", "position": "班长", "isFriend": true, "isSelf": false }
  ]
}
```

> `q` 为空时返回 `{"users": []}`。排除自己与未完成首次设置的账号。

---

#### `GET /api/users/{id}/profile` — 同学资料

**权限：** 登录，且**必须已把对方加为好友**（看自己除外）

**成功响应**

```json
{
  "profile": {
    "id": 13,
    "name": "王五",
    "avatar": "/api/avatar/13?v=...",
    "nickname": "",
    "position": "班长",
    "position2": "",
    "signature": "",
    "birthday": "",
    "signatureHidden": false,
    "birthdayHidden": true,
    "hasBirthday": false,
    "online": true,
    "lastSeenAt": "2026/9/25 09:00:00",
    "mutual": true,
    "isFriend": true,
    "self": false,
    "since": ""
  }
}
```

> 签名 / 生日**关着就不下发**（返回空串 + `xxxHidden: true`），不是「返回了但前端别显示」。
> `since` 目前恒为空串（源码未实现好友时长）。

**错误**：404 `用户不存在`；403 `只有好友才能查看资料` /
`无法查看该同学的资料`（对方拉黑了我）

---

### 5.11 生日

#### `GET /api/birthday` — 今日生日与祝福

**权限：** 登录

**成功响应**

```json
{
  "date": "2026-09-25",
  "people": [ { "id": 13, "name": "王五", "position": "班长", "isSelf": false, "isFriend": true } ],
  "wishes": [ { "id": 1, "userId": 12, "name": "张三", "text": "生日快乐！", "at": "2026/9/25 09:00:00", "mine": true } ],
  "mine": { "id": 1, "userId": 12, "name": "张三", "text": "生日快乐！", "at": "2026/9/25 09:00:00", "mine": true }
}
```

> 生日**只存月-日**（`MM-DD`），不存年份。没人过生日时 `people` 为空数组。
> `mine` 为自己那条祝福，没有则为 `null`。

---

#### `POST /api/birthday/wish` — 送祝福

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `text` | string | 是 | ≤60 字符 |

**成功响应**

```json
{ "ok": true, "wish": { "id": 1, "userId": 12, "name": "张三", "text": "生日快乐！", "at": "2026/9/25 09:00:00", "mine": true } }
```

> 同一个人对同一场生日**只有一条**：再发就是改。

**错误**：400 `今天没有人过生日` / `祝福不能为空`

---

#### `DELETE /api/birthday/wish` — 撤回祝福

**权限：** 登录（只能撤自己的）

**成功响应**

```json
{ "ok": true, "removed": 1 }
```

---

### 5.12 「我的」设置与头像

#### `PUT /api/me/gender` — 改性别

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `gender` | string | 是 | `male` / `female` / `""`（清空） |

**成功响应**

```json
{ "ok": true, "gender": "male" }
```

**错误**：400 `参数不对`

---

#### `PUT /api/me/birthday` — 设置生日

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `birthday` | string | 是 | `MM-DD`（如 `09-26`）；必须是真实存在的日期（`02-29` 合法）；空串 = 清除 |

**成功响应**

```json
{ "ok": true, "user": { "...": "用户对象" } }
```

**错误**：400 `生日格式应为 月-日，比如 09-26`

---

#### `PUT /api/me/signature` — 个性签名与可见性

**权限：** 登录

**请求体**（至少给一个字段）

| 字段 | 类型 | 说明 |
|---|---|---|
| `signature` | string | ≤30 字符；换行/制表会被替换成空格 |
| `showSignature` | bool | 签名是否可见（默认 true） |
| `showBirthday` | bool | 生日是否可见（默认 false） |

**成功响应**

```json
{ "ok": true, "user": { "...": "用户对象" } }
```

**错误**：400 `没有要修改的内容`

---

#### `PUT /api/me/profile` — 昵称与昵称开关

**权限：** 登录

**请求体**（至少给一个字段）

| 字段 | 类型 | 说明 |
|---|---|---|
| `nickname` | string | ≤20 字符；**不能包含换行或制表符** |
| `nicknameWall` | bool | 留言墙是否用昵称代替真名 |
| `nicknameDM` | bool | 悄悄话是否用昵称代替真名 |

**成功响应**

```json
{ "ok": true, "user": { "...": "用户对象" } }
```

**错误**：400 `没有要修改的内容` / `昵称不能包含换行或制表符`

---

#### `POST /api/me/avatar` — 上传头像

**权限：** 登录

**请求体**：`multipart/form-data`，字段名 `file`

**限制**：jpg / jpeg / png / webp / gif，≤1MB（服务端实际按 2MB 收，留 multipart 余量），
且做内容魔数校验。

**成功响应**

```json
{ "ok": true, "user": { "...": "用户对象（avatar 已更新）" } }
```

**错误**：400 `请用表单上传头像` / `上传数据格式错误` / `没有收到图片` /
`头像只支持 jpg / png / webp / gif` / `文件内容与类型不符（...）`；
413 `头像不能超过 1MB`；500 `保存头像失败：<原因>`

> 文件名为 `{用户id}.{ext}`，同一用户只保留一份（上传新头像会清掉其它扩展名的旧文件）。
> 用户的 `avatar` 字段只存**版本时间戳**，URL 靠 `?v=` 破缓存。

---

#### `GET /api/avatar/{id}` — 读取头像

**权限：** 登录

**成功响应**：二进制流。`Cache-Control: public, max-age=31536000, immutable`

**错误**：404 `还没有头像`

---

### 5.13 后台管理

> **后台管理整体只有超管能进**：普通用户和管理员连入口都看不到，接口直接 403。

#### `GET /api/admin/users` — 用户列表

**权限：** 超管

**成功响应**

```json
{
  "users": [
    {
      "id": 12,
      "username": "stu01",
      "display_name": "张三",
      "student_id": "20260001",
      "role_level": 1,
      "position": "班长",
      "position2": "",
      "first_login": 0,
      "created_at": "2026/9/1 08:00:00",
      "last_login_at": "2026/9/25 09:00:00",
      "last_seen_at": "2026/9/25 09:00:00",
      "last_seen_action": "set_profile",
      "setup_done": true,
      "gender": "male",
      "birthday": "09-26",
      "anonCode": "K7",
      "nickname": "",
      "nicknameWall": false,
      "nicknameDM": false,
      "signature": "",
      "showSignature": true,
      "showBirthday": false,
      "avatar": "1758000000000",
      "annSeen": [1, 2],
      "friends": [13],
      "blocked": []
    }
  ],
  "me": { "...": "用户对象（camelCase）" }
}
```

> **返回的是用户记录原文**（学号、职位等后台要显示的细节都保留），
> 但 `password_hash` 与 `anonCodeHistory` **已在序列化后剔除**。
> 按学号排序（学号非数字的排最后）。
> `setup_done` 的判定：`first_login == 0` **或**（已设过密码 **且** 已选职位）
> ——避免异常数据导致误判「待首次设置」。

---

#### `POST /api/admin/reset-user` — 重置账号

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 是 | 目标用户（可含自己） |

**成功响应**

```json
{ "ok": true, "newPassword": "Ab3x9kQz", "username": "stu01", "displayName": "张三" }
```

> 重置 = 打回首次登录前：清空职位、第二职位、匿名代号与等级，签发 8 位随机密码，
> **旧会话全部作废**。

**错误**：400 `缺少 userId`；404 `用户不存在`

---

#### `POST /api/admin/create-user` — 创建账号

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `name` | string | 是 | 姓名（用于生成拼音账号） |
| `studentId` | string | 是 | 学号 |

**成功响应**

```json
{ "ok": true, "username": "zs20260001", "displayName": "张三", "password": "Ab3x9kQz" }
```

> 账号 = 姓名拼音首字母 + 学号；密码为随机 8 位，由管理员转交同学。
> 新账号处于「待首次设置」。

**错误**：400 `请输入姓名和学号` / `无法识别姓名拼音：{name}`；
409 `账号已存在：{username}`

---

#### `POST /api/admin/set-role` — 设置职位

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 是 | 目标用户 |
| `position` | string | 是 | 主职位，必须合法 |
| `position2` | string | 否 | 第二职位，不能与主职位相同 |

**成功响应**

```json
{ "ok": true, "user": { "...": "用户对象" } }
```

**错误**：404 `用户不存在`；400 `职位无效，请重新选择` / `两个职位不能选同一个` /
`「班长」已满（限额 2 人），请选择其他职位`；403 `不能修改同级超管账号的权限`

> **不能修改同级超管**（目标当前等级 ≥2 时）。目标原占职位即使已满也可保留。

---

#### `POST /api/admin/set-perms` — 设置专项权限点

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 是 | 目标用户 |
| `perms` | string[] | 否 | 权限点数组；**未知权限点被丢弃** |

**成功响应**

```json
{ "ok": true, "user": { "...": "用户对象（perms 已更新）" }, "perms": ["manage_schedule"], "ignored": ["root"] }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `perms` | string[] | 实际生效的权限点（白名单过滤 + 去重） |
| `ignored` | string[] | 被丢弃的未知权限点 |

**错误**：404 `用户不存在`；403 `不能修改同级超管账号的权限`

---

#### `GET /api/admin/positions` — 职位与名额

**权限：** 超管

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 否 | 目标用户；其原占职位即使已满也保持可选（别名 `exempt`） |

**成功响应**

```json
{
  "positions": [
    { "position": "班主任", "limit": 1, "used": 1, "available": false },
    { "position": "我不是以上职位", "limit": null, "used": 12, "available": true }
  ]
}
```

---

#### `POST /api/admin/set-gender` — 改别人的性别

**权限：** 超管（性别是隐私字段，管理员不能改）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 是 | 目标用户 |
| `gender` | string | 是 | `male` / `female` / `""`（清空） |

**成功响应**：`{ "ok": true }`

**错误**：400 `参数不对`；404 `用户不存在`

---

#### `POST /api/admin/set-anon-code` — 设置匿名代号

**权限：** 电教委员（按职位判定）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `userId` | int | 是 | 目标用户 |
| `code` | string | 否 | **1 个字母 + 1 个数字**（如 `K7`）；留空 = 随机生成一个未占用的 |

**成功响应**

```json
{ "ok": true, "code": "K7", "history": [ { "code": "M3", "until": "2026/9/20 08:00:00" } ] }
```

> 旧代号进历史（只增不删），历史最多 20 条。

**错误**：404 `用户不存在`；400 `代号格式应为「1 个字母 + 1 个数字」，如 K7` /
`代号 {code} 已经被别人用了`；500 `代号已用尽，请手动指定一个`

---

#### `GET /api/admin/logs` — 操作日志

**权限：** 超管，且**必须是电教委员**

> 非电教委员的超管（班主任）返回 **503** `日志功能维护中，请稍后再试`
> （附 `maintenance: true`），而不是 403。

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `limit` | int | 否 | 默认 200，最大 1000 |

**成功响应**

```json
{
  "logs": [
    { "id": 900, "actor": "stu01", "action": "edit_memo", "target": "2026-09-25/语文", "detail": "新增 2 项：…", "created_at": "2026/9/25 08:12:33", "actor_name": "张三" }
  ]
}
```

> 日志只保留 7 天。`actor_name` 是显示名（`system` 显示为「系统」）。

---

#### `GET /api/admin/raw-logs` — 原始操作日志

**权限：** 超管，且必须是电教委员（否则 403 `仅电教委员可查看原版日志`）

**查询参数**：`limit`（默认 1000，最大 5000）

**成功响应**

```json
{ "logs": [ { "id": 900, "actor": "...", "action": "...", "target": "...", "detail": "...", "created_at": "..." } ] }
```

> 不做 `actor_name` 加工。

---

#### `GET /api/admin/ai-stats` — AI 用量统计

**权限：** 超管，且必须是电教委员（否则 403 `权限不足：AI 管理仅电教委员可访问`）

**成功响应**

```json
{
  "stats": {
    "calls": 120,
    "inChars": 5000,
    "outChars": 8000,
    "total": 13000,
    "tokCalls": 0,
    "inTok": 0,
    "outTok": 0,
    "mode": "astrbot",
    "tokNote": "当前是 AstrBot 模式：它的接口不返回 token 用量，……",
    "updatedAt": "2026-09-25T08:00:00Z",
    "byUser": [ { "id": "12", "name": "张三", "calls": 20, "inChars": 800, "outChars": 1200, "total": 2000, "tokCalls": 0, "inTok": 0, "outTok": 0, "lastAt": "2026-09-25T08:00:00Z" } ]
  }
}
```

> 没有统计数据时返回 `{"stats": null}`。`mode` 恒为 `astrbot` 或 `openai`。

---

#### `DELETE /api/admin/users/{id}` — 删除账号

**权限：** 超管

**成功响应**：`{ "ok": true }`

**错误**：400 `不能删除自己的账号`；404 `用户不存在`；403 `不能删除同级超管账号`

---

#### `GET /api/admin/dm-reports` — 悄悄话举报列表

**权限：** 电教委员

**成功响应**

```json
{
  "reports": [
    {
      "id": 90,
      "reason": "内容不当",
      "reportedAt": "2026/9/25 09:00:00",
      "reporter": "张三",
      "fromName": "王五",
      "toName": "李四",
      "anonymous": false,
      "text": "被举报的正文",
      "context": [ { "id": 89, "text": "...", "at": "...", "by": "王五", "mine": false, "reportId": false } ]
    }
  ]
}
```

> `context` 是同一会话的**最后 20 条**。这里给的是**真实姓名**（含匿名消息的发件人）
> ——追责就靠这个。解不开密文的记录会被跳过（一条坏数据不会让整个页面打不开）。

---

#### `POST /api/admin/dm-reports/{id}/done` — 标记举报已处理

**权限：** 电教委员

**路径参数**：`id`（消息 id）

**成功响应**：`{ "ok": true }`

**错误**：404 `消息不存在`

> 只标记「已处理」，**不删消息**（保留记录方便回查）。

---

#### `GET /api/admin/syslog` — 系统日志尾部

**权限：** 超管，且必须是电教委员（否则 403 `仅电教委员可查看系统日志`）

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `lines` | int | 否 | 默认 300，最大 2000 |

**成功响应**

```json
{ "path": "<日志文件绝对路径>", "custom": "<后台配置的路径>", "lines": ["..."] }
```

> 大文件只读**末尾 1MB**。读不到时返回 404
> `未找到系统日志文件：请通过 SYSLOG_PATH 或后台设置服务器上的日志绝对路径`；
> 读取失败返回 500 `系统日志读取失败，请检查文件权限或改配 SYSLOG_PATH`。

---

#### `PUT /api/admin/syslog` — 配置日志路径

**权限：** 超管，且必须是电教委员（否则 403 `仅电教委员可配置日志路径`）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `path` | string | 是 | 服务器上的**绝对路径**（以 `/` 开头，≤300 字符）；空串 = 清除并恢复自动探测 |

**路径白名单**（读取时同样校验）：

- 目录：`/www/wwwlogs`、`/www/server/nginx/logs`、`/var/log`、`/tmp`，
  以及数据目录下的 `logs` 子目录；
- 扩展名：`.log` / `.txt` / `.out`；
- 拒绝：路径含 `..`、数据库文件名，以及真实路径里含 `proc` / `sys` / `etc` 目录段。

**成功响应**

```json
{ "ok": true, "path": "/var/log/example.log" }
```

**错误**：400 `路径需为服务器上的绝对路径（以 / 开头，如 /www/wwwlogs/xxx.log）` /
`日志路径不合法：只允许 … 的 .log/.txt/.out 文件`

---

#### `GET /api/position-limits` — 职位名额

**权限：** 电教委员

**成功响应**

```json
{
  "limits": { "班主任": 1, "班长": 2, "我不是以上职位": null },
  "used": { "班主任": 1, "班长": 1, "我不是以上职位": 12 },
  "order": ["班主任", "班长", "..."],
  "configurable": ["班主任", "班长", "..."]
}
```

> `configurable` 是「允许在后台调整名额」的职位（不含「我不是以上职位」）。

---

#### `PUT /api/position-limits` — 调整职位名额

**权限：** 电教委员

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `limits` | object | 是 | 职位名 → 名额（整数或纯数字字符串）；**补丁语义**，没传的职位保持原样 |

**成功响应**

```json
{ "ok": true, "limits": { "...": "同上" }, "used": { "...": "同上" }, "order": ["..."], "configurable": ["..."] }
```

**错误**：400 `参数不对` / `没有要保存的职位名额` / `职位「{p}」不存在` /
`「{p}」本来就不限名额，不能设置` / `「{p}」的名额必须是 1~999 的整数` /
`「{p}」现在已经有 {used} 个人了，名额不能设成 {n}`

> 传回默认值等于恢复默认（删掉覆盖值）。

---

### 5.14 AI 助手

> 本站**不跑模型**，只做代理：把请求转发给配置好的上游，并把上游的 SSE 流原样转给浏览器。

#### `GET /api/ai/status` — AI 开关与模型

**权限：** 登录

**成功响应**

```json
{
  "enabled": true,
  "mode": "astrbot",
  "name": "小助手",
  "models": [ { "id": "gpt-4o", "label": "GPT-4o", "sub": "gpt-4o", "isDefault": true } ]
}
```

> **不下发** `baseUrl` / `apiKey`。

---

#### `GET /api/ai-chat` — 读取 AI 配置

**权限：** 电教委员

**成功响应**

```json
{
  "config": {
    "enabled": true,
    "mode": "astrbot",
    "astrbotUrl": "https://<上游地址>",
    "astrbotKey": "",
    "hasAstrbotKey": true,
    "systemPrompt": "",
    "dailyLimit": 20,
    "context": true,
    "ctxDays": 7,
    "assistantName": "小助手",
    "defaultName": "AstrBot",
    "models": [ { "id": "gpt-4o", "label": "GPT-4o", "model": "gpt-4o", "baseUrl": "https://<上游地址>", "provider": "openai", "isDefault": true, "hasKey": true } ]
  }
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `astrbotKey` | string | 恒为空串 |
| `hasAstrbotKey` | bool | 是否已配置 AstrBot Key |
| `models[].hasKey` | bool | 该模型卡片是否填了 Key（**不回显 Key 本身**） |

---

#### `PUT /api/ai-chat` — 保存 AI 配置

**权限：** 电教委员

**请求体**：整体放在 `config` 里，也接受直接平铺。

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `enabled` | bool | 否 | 是否启用 AI 助手 |
| `mode` | string | 否 | `astrbot`（默认）/ `openai` |
| `astrbotUrl` | string | 否 | AstrBot 地址 |
| `astrbotKey` | string | 否 | AstrBot Key |
| `systemPrompt` | string | 否 | OpenAI 兼容模式的系统提示词 |
| `dailyLimit` | int | 否 | 每人每天次数上限；`0` = 不限 |
| `context` | bool | 否 | 是否注入班级上下文 |
| `ctxDays` | int | 否 | 上下文天数，**只能是 7 / 30 / 90 / 180 / 365** |
| `assistantName` | string | 否 | 助手显示名 |
| `models` | array | 否 | 模型卡片数组，见下 |

模型卡片：`{id, label, model, baseUrl, apiKey, provider, isDefault}`

| 规则 | 说明 |
|---|---|
| 最多 10 张 | 超出部分被丢弃 |
| `label` 与 `model` 全空 | 该卡片被跳过 |
| `label` 空 / `model` 空 | 互相顶替 |
| `id` | **必须稳定**；空或重复时用 `label`（重复则 `label (2)`、`label (3)`…） |
| `apiKey` 传空串 | **保留原值**（按 `id` 匹配旧卡片） |
| `isDefault` | 有且只有一个；勾多个只认第一个，一个没勾则认第一张 |

**成功响应**：`{ "ok": true }`

**错误**：400 `数据格式错误` / `上下文天数只能是 7/30/90/180/365`

---

#### `POST /api/ai/test` — 测试模型连通性

**权限：** 电教委员

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `modelId` | string | 否 | 要测试的模型卡片 id；缺省用默认卡片 |

**成功响应**

```json
{ "ok": true, "reply": "上游返回的前 500 字" }
```

**错误**：400 `AI 未配置（AstrBot 地址 / API Key）` /
`AI 未配置：请先在后台添加一个模型卡片` /
`模型「{label}」还没填：接口地址、API Key、模型 ID`；
502 `连不上上游：<原因>` / `上游返回 {status}：<上游前 200 字>`

---

#### `GET /api/ai/context-preview` — 预览注入的班级上下文

**权限：** 电教委员

**成功响应**

```json
{ "context": "以下是本班网站的实时数据…", "length": 1234, "errors": [] }
```

---

#### `POST /api/ai/chat` — AI 对话（SSE 流）

**权限：** 登录

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `message` | string | 是 | ≤8000 字 |
| `modelId` | string | 否 | 模型卡片 id；**只认后台配置的卡片**，非法则回落到默认卡片 |
| `history` | array | 否 | 历史消息 `[{role, content}]`；最多 20 条、合计 ≤24000 字、单条 ≤8000 字 |

**成功响应** `200`，`Content-Type: text/event-stream`

SSE 帧格式：

```
: ok

data: {"delta": "增量文本", "mode": "append"}

data: {"delta": "完整文本", "mode": "replace"}

data: [DONE]

```

| 帧 | 含义 |
|---|---|
| `: ok` | **注释帧**，表示流已建立（避免反代等待上游正文） |
| `{"delta": "...", "mode": "append"}` | 增量文本（上游是 SSE 流时） |
| `{"delta": "...", "mode": "replace"}` | **整段替换**（上游返回一次性 JSON 时） |
| `data: [DONE]` | 结束 |
| 错误帧 | 上游异常时以错误帧返回（帧内含错误文案），不是 HTTP 错误 |

**错误**（均为 4xx/5xx，发生在建立流之前）

| 状态码 | 文案 |
|---|---|
| 403 | `AI 助手未启用，请联系管理员在后台开启` |
| 400 | `消息不能为空` / `消息不能超过 8000 字` / `单条历史消息不能超过 8000 字` |
| 400 | `AI 未配置（AstrBot 地址 / API Key）` / `AI 未配置：请先在后台添加一个模型卡片` / `模型「{label}」还没填：接口地址、API Key、模型 ID` |
| 429 | `今日次数已用完（每天 {N} 次），明天再来吧` |
| 500 | `保存 AI 用量失败：<原因>` |
| 502 | `连不上上游：<原因>` / 上游错误的友好化文案 |

> 上游返回的原始错误文本**只有电教委员**能看到（含 Key 的风险）。
> 客户端在注入上下文时会附带运行环境说明，避免上游调用群聊类工具。

---

#### `GET /api/admin/astrbot-sessions` — AstrBot 会话列表

**权限：** 电教委员

**成功响应**

```json
{
  "total": 30,
  "ours": 12,
  "activeCount": 10,
  "stale": ["memoapp-u99"],
  "list": [ { "id": "memoapp-u12", "title": "会话", "updatedAt": "2026-09-25T08:00:00Z", "active": true } ]
}
```

> 只列出本站创建的会话（`session_id` 以 `memoapp-` 开头）。
> `active` = 该会话对应的用户仍在名册中。

**错误**：400 `AI 未配置 AstrBot 地址 / API Key`；502 `连不上 AstrBot：<原因>` /
`AstrBot 返回 {status}：<前 200 字>`

---

#### `POST /api/admin/astrbot-sessions/clean` — 清理 AstrBot 会话

**权限：** 电教委员

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `ids` | string[] | 是 | 要删除的会话 id 数组 |

> **只清理**：本站创建（`memoapp-` 前缀）**且**当前没有对应用户的会话。

**成功响应**：回传上游的清理结果（字段结构由上游决定，源码未做归一）。

**错误**：400 `没有可清理的会话（只会清理本站创建、且当前无人在用的会话）` /
`AI 未配置 AstrBot 地址 / API Key`；502 `连不上 AstrBot：<原因>`

---

### 5.15 其它设置

#### `GET /api/countdown` / `PUT /api/countdown` — 倒计时

**权限：** GET 登录；PUT 超管

**GET 成功响应**

```json
{
  "enabled": true,
  "items": [ { "label": "期末考试", "date": "2026-10-15", "daysLeft": 20 } ],
  "today": "2026-09-25"
}
```

> `daysLeft` 为 `null` 表示日期非法。

**PUT 请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `enabled` | bool | 否 | |
| `items` | array | 否 | `[{label, date}]`；label ≤30 字符；**label 为空或日期非法的条目直接丢弃**（不报错）；最多 10 条 |

**PUT 成功响应**：`{ "ok": true }`

**错误**：400 `倒计时最多 10 个`

---

#### `GET /api/term` / `PUT /api/term` — 学期设置

**权限：** GET 登录；PUT 超管

**GET 成功响应**

```json
{ "academicYear": "2026-2027", "termStart": "2026-09-01", "termEnd": "2027-01-22" }
```

**PUT 请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `academicYear` | string | 否 | 学年名称 |
| `termStart` | string | 否 | 开学日 `YYYY-MM-DD` |
| `termEnd` | string | 否 | 学年最后一天 `YYYY-MM-DD` |

**PUT 成功响应**：`{ "ok": true }`

**错误**：400 `开学日格式错误` / `学年最后一天格式错误` /
`学年最后一天不能早于开学日`

> 学期总天数**含首尾两天**。

---

#### `GET /api/home-layout` / `PUT /api/home-layout` — 主页布局

**权限：** GET 登录；PUT 电教委员

**GET 成功响应**

```json
{
  "blocks": [
    { "id": "b1", "type": "builtin", "hidden": false, "key": "greeting" },
    { "id": "b9", "type": "text", "hidden": false, "title": "公告", "text": "内容", "url": null, "desc": null }
  ],
  "canEdit": true,
  "updatedAt": "2026/9/25 08:00:00",
  "updatedBy": "李四",
  "classTitle": "我的班级"
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `blocks[].type` | string | `builtin` / `text` / `link` |
| `blocks[].key` | string | null | 内置块的 key，见下 |
| `blocks[].hidden` | bool | 是否隐藏 |
| `canEdit` | bool | 当前用户是不是电教委员（只是「要不要显示编辑按钮」的提示） |

内置块 key（`type=builtin` 时可用）：
`greeting`、`countdown`、`progress`、`weather`、`birthday`、`homework`、`duty`、`notices`。

**PUT 请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `blocks` | array | 是 | 内容块数组，最多 40 个 |
| `classTitle` | string | 否 | 班级标题；空串 = 用默认文案 |

块结构：`{id?, type, hidden?, key?, title?, text?, url?, desc?}`

| 规则 | 说明 |
|---|---|
| `id` | 前端生成（拖动排序靠它认块）；空或撞了由服务端补（`b1`、`b1-2`…），**不报错** |
| `type` | 必须是 `builtin` / `text` / `link`，否则 400 |
| 校验 | 一律 400 报错，**不做「悄悄修正」**（去重 / 丢块会让用户以为存成功了） |

**PUT 成功响应**

```json
{ "ok": true, "blocks": [ "..." ], "updatedAt": "2026/9/25 08:00:00", "updatedBy": "李四", "classTitle": "我的班级" }
```

**错误**：400 `参数不对` / `内容块最多 40 个` / `第 {n} 个内容块的类型不对`

---

#### `GET /api/weather` — 天气

**权限：** 登录

**查询参数**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `refresh` | string | 否 | `"1"` = 强制刷新（绕过 10 分钟缓存） |

**成功响应**（恒 200；失败用 `ok:false` + `error` 表达，不走 HTTP 错误码）

```json
{
  "ok": true,
  "city": "上海",
  "lat": 31.23,
  "lon": 121.47,
  "temperature": 22.5,
  "...": "上游载荷原样透传",
  "cached": false,
  "stale": false
}
```

失败时：

```json
{ "ok": false, "error": "天气获取失败：<原因>", "city": "上海", "lat": 31.23, "lon": 121.47 }
```

功能关闭时：

```json
{ "ok": false, "error": "天气功能已关闭", "city": "", "lat": null, "lon": null }
```

> 外网抽风时若缓存未过期，会返回旧数据并标记 `stale: true`。

---

#### `GET /api/weather/settings` / `PUT /api/weather/settings` — 天气设置

**权限：** GET 登录；PUT 电教委员

**GET 成功响应**

```json
{ "ok": true, "settings": { "city": "上海", "lat": 31.23, "lon": 121.47, "enabled": true } }
```

**PUT 请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `enabled` | bool | 否 | |
| `city` | string | 否 | ≤20 字符；非空 |
| `lat` | number | 否 | -90~90；与 `lon` 同时给且合法时直接采用 |
| `lon` | number | 否 | -180~180 |

> 只传 `city` 时服务端自行查坐标；查不到就**保留旧坐标、只改名字**。

**PUT 成功响应**

```json
{ "ok": true, "settings": { "city": "上海", "lat": 31.23, "lon": 121.47, "enabled": true } }
```

**错误**：400 `城市名不能为空`

---

#### `GET /api/client-download` / `PUT /api/client-download` — 客户端下载配置

**权限：** GET 公开（登录前可用）；PUT 电教委员

**GET 成功响应**

```json
{
  "info": {
    "version": "1.2.0",
    "date": "2026-09-18",
    "installerUrl": "https://<下载地址>",
    "installerSize": "88 MB",
    "installerCode": "",
    "installerSha256": "<64 位十六进制>",
    "portableUrl": "https://<下载地址>",
    "portableSize": "82 MB",
    "portableCode": "",
    "portableSha256": "<64 位十六进制>",
    "notes": "更新说明第一行\n更新说明第二行",
    "updatedAt": "2026-09-18T00:00:00Z",
    "updatedBy": "stu01"
  },
  "canEdit": false
}
```

| 字段 | 长度上限 | 说明 |
|---|---|---|
| `version` | 32 | |
| `date` | 10 | `YYYY-MM-DD` |
| `installerUrl` / `portableUrl` | 500 | 支持 HTTP(S) 链接，或 `/downloads/` 下的单个文件名（安装版 .exe，免安装版 .zip） |
| `installerSize` / `portableSize` | 24 | |
| `installerCode` / `portableCode` | 32 | |
| `installerSha256` / `portableSha256` | 64 | 64 位十六进制或留空；留空时服务端按实际文件现算 |
| `notes` | 1000 | |
| `updatedAt` / `updatedBy` | 40 | **服务端生成**，不可写 |

**PUT 请求体**：接受 `{info: {...}}` 或直接平铺 `{...}`；只写前 11 个字段
（`updatedAt`/`updatedBy` 由服务端生成）。

**PUT 成功响应**

```json
{ "ok": true, "info": { "...": "同上结构" } }
```

**错误**：400 `发布日期格式应为 2026-09-18 这样` /
`安装版链接要以 http:// 或 https:// 开头` /
`免安装版链接要以 http:// 或 https:// 开头` /
`SHA-256 校验值应为 64 位十六进制，或留空`

---

#### `GET /api/client-endpoint` — 服务端地址

**权限：** 公开（桌面客户端定期轮询，发现地址变了就自动切过去）

**成功响应**

```json
{
  "serverUrl": "https://school.example.com",
  "explicit": false,
  "siteVersion": "v3.6.30",
  "sessionDays": 30
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `serverUrl` | string | 后台显式配置时用配置值（`explicit: true`）；否则按 `Host` + `X-Forwarded-Proto` 推导；推不出来时为**空串**（客户端保持原地址） |
| `explicit` | bool | 是否显式配置 |

> `Host` 头是客户端可伪造的，服务端只放行主机名/IP 真正需要的字符
> （字母数字与 `.` `-` `:` `[` `]`），长度 ≤100。

---

#### `GET /api/push` / `PUT /api/push` — 每日推送配置

**权限：** 超管

**GET 成功响应**

```json
{ "push": { "enabled": true, "url": "https://<Webhook 地址>", "time": "08:00", "format": "text", "method": "POST" } }
```

**PUT 请求体**（放在 `push` 对象里）

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `enabled` | bool | 否 | 启用时 `url` 不能为空 |
| `url` | string | 否 | ≤500 字符；**只允许公网 http/https**（见下） |
| `time` | string | 否 | 推送时刻，规范化成 `HH:MM`（非法回落 `08:00`） |
| `format` | string | 否 | `text` / `markdown` / `feishu`（非法回落 `text`） |
| `method` | string | 否 | `GET` / `POST`（其它按 `POST`） |

**Webhook 地址限制**（防 SSRF）：只允许 `http://` / `https://`；拒绝环回、私有、
链路本地、组播、未指定 IP（含 IPv4-mapped IPv6），拒绝 `localhost` /
`*.localhost` / `*.local` / `*.internal` 域名。

**PUT 成功响应**

```json
{ "ok": true, "push": { "enabled": true, "url": "...", "time": "08:00", "format": "text", "method": "POST" } }
```

**错误**：400 `启用推送需要填写 Webhook 地址` /
`Webhook 地址格式不对，应形如 https://example.com/hook` /
`Webhook 地址只支持 http:// 或 https://` / `Webhook 地址缺少主机名` /
`Webhook 地址不能指向本机或内网地址` / `Webhook 地址不能指向本机或内网域名`

---

#### `POST /api/push/test` — 试发推送

**权限：** 超管

**成功响应**

```json
{ "ok": true, "status": 200, "bytes": 128 }
```

失败时（仍是 200）：

```json
{ "ok": false, "error": "<原因>" }
```

> 未启用或未配置地址时返回 `{ "ok": false, "error": "未启用或未配置地址" }`。
> **不回显上游响应体**（可能带 Webhook 令牌）。

---

#### `GET /api/backups` / `POST /api/backups/run` — 备份

**权限：** 超管

**GET 成功响应**

```json
{
  "backups": [ { "file": "classmemo-2026-09-25.sqlite3", "size": 1048576, "time": "2026/9/25 08:00:00" } ],
  "dir": "<备份目录绝对路径>"
}
```

> 只列出 `classmemo-YYYY-MM-DD.sqlite3`（自动）与 `classmemo-manual-*.sqlite3`（手工）
> 两种命名，按修改时间倒序。

**POST 成功响应**

```json
{ "ok": true, "path": "<生成的文件绝对路径>" }
```

**错误**：500 `备份失败：<原因>`

---

### 5.16 作业附件

> 详见 [§6 附件与上传规范](#6-附件与上传规范)。

#### `POST /api/attachments` — 上传作业附件

**权限：** 管理员+

**请求体**：两种来源都支持

1. `multipart/form-data`：

   | 字段 | 类型 | 必填 | 说明 |
   |---|---|---|---|
   | `file` | file | 是 | 文件本体 |
   | `date` | string | 是 | `YYYY-MM-DD` |
   | `subject` | string | 是 | 合法学科 |
   | `name` | string | 否 | 显示名（≤80 字符） |
   | `dataUrl` | string | 否 | 旧版 base64 通道（没有 `file` 字段时使用） |

2. `application/json`（旧版页面兼容）：

   ```json
   { "date": "2026-09-25", "subject": "语文", "name": "图片.png", "dataUrl": "data:image/png;base64,..." }
   ```

**成功响应**

```json
{ "ok": true, "attachment": { "id": "abc123xyz", "file": "abc123xyz.png", "kind": "image", "mime": "image/png", "name": "图片.png", "size": 12345, "by": "李四", "at": "2026/9/25 08:00:00", "expiresAt": "2026-09-28" } }
```

**错误**：400 `日期格式错误` / `学科无效` / `没有收到文件` /
`不支持的文件类型（图片 jpg/png/gif/webp，文档 pdf/word/excel/ppt/txt/md，压缩包 zip/7z/rar）` /
`文件内容与类型不符（<原因>）` / `仅支持图片文件` / `仅支持 jpg / png / gif / webp` /
`文件内容无效`；
413 `图片不能超过 10MB` / `文档不能超过 100MB` / `压缩包不能超过 100MB` /
`上传内容过大`；
500 `上传目录不可写` / `文件保存失败`

> 附件默认到期：**上传日起 3 天**。base64 通道**仅支持图片**。

---

#### `GET /api/attachments/{date}/{subject}/{id}` — 下载作业附件

**权限：** 登录

**路径参数**：`date`（`YYYY-MM-DD`）、`subject`（学科）、`id`（附件 id）

**成功响应**：二进制流。

- 图片 `inline`，其它 `attachment`；
- `Content-Disposition: {inline|attachment}; filename="download{ext}"; filename*=UTF-8''{编码}`；
- `Cache-Control: private, max-age=86400`。

**错误**：404 `附件不存在` / `文件已丢失`

---

#### `PATCH /api/attachments/{date}/{subject}/{id}` — 调整到期时间

**权限：** 超管

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `expiresAt` | string | 是 | `YYYY-MM-DD` 或 `never`（永不过期） |

**成功响应**

```json
{ "ok": true, "attachment": { "...": "附件对象" } }
```

**错误**：400 `到期格式应为 YYYY-MM-DD 或 never`；404 `附件不存在`

---

#### `DELETE /api/attachments/{date}/{subject}/{id}` — 删除作业附件

**权限：** 超管

**成功响应**：`{ "ok": true }`（附件不存在也返回 200）

---

### 5.17 Dino 排行榜

#### `GET /api/dino/leaderboard` — 排行榜

**权限：** 登录

**成功响应**

```json
{
  "rows": [ { "rank": 1, "id": 12, "name": "张三", "username": "stu01", "score": 1200, "updatedAt": "2026-09-25T08:00:00Z" } ],
  "myBest": 350,
  "myRank": 12,
  "totalScore": 54321
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `rows` | array | 按分数降序；同分则更新时间升序、再按 userId 升序 |
| `myBest` | int | 我的最佳成绩（没有则 0） |
| `myRank` | int | null | 我的名次（没有成绩则 null） |
| `totalScore` | int | **班级累计总分**（每一局都累加，不只最佳成绩） |

---

#### `POST /api/dino/score` — 提交成绩

**权限：** 登录（身份只来自会话，请求体里的 `userId` 一律忽略）

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `score` | int | 是 | 0 ~ 1000000 |

**成功响应**

```json
{ "ok": true, "best": 1200, "rank": 1, "improved": true, "totalScore": 54321 }
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `best` | int | 提交后的个人最佳成绩 |
| `rank` | int | null | 提交后的名次 |
| `improved` | bool | 本次是否刷新了最佳成绩 |
| `totalScore` | int | 提交后的班级累计总分 |

**错误**：400 `score 必须是 0 到 1000000 之间的整数`

---

### 5.18 旧客户端更新检查

#### `GET /downloads/latest.json`

**权限：** 公开（**非** `/api/` 前缀；必须注册在静态资源之前，否则静态目录里残留的旧文件会先被吐出去）

**成功响应** `200`，`Cache-Control: no-cache`

```json
{
  "version": "1.2.0",
  "date": "2026-09-18",
  "installer": "https://<下载地址>",
  "portable": "https://<下载地址>",
  "installerSize": "88 MB",
  "portableSize": "82 MB",
  "notes": ["更新说明第一行", "更新说明第二行"]
}
```

> `notes` 按 `\n` 切分、trim、过滤空行；无 notes 时为 `[]`。

---

## 6. 附件与上传规范

### 6.1 四个上传入口

| 入口 | 路径 | 允许类型 | 大小上限 | 到期 |
|---|---|---|---|---|
| 作业附件 | `POST /api/attachments` | 图片 / 文档 / 压缩包（见 6.2） | 图片 10MB，其余 100MB | 上传日起 **3 天** |
| 公告附件 | `POST /api/announcements/{id}/attachments` | 图片 / 文档 / 压缩包 | 图片 10MB，其余 100MB | **永不过期** |
| 班费凭据 | `POST /api/funds/{id}/attachments` | **仅图片** | 10MB | **永不过期** |
| 头像 | `POST /api/me/avatar` | jpg / jpeg / png / webp / gif | **1MB** | — |

### 6.2 扩展名白名单（按扩展名小写匹配）

| 类别 | 扩展名 | MIME |
|---|---|---|
| **图片**（≤10MB） | `.jpg` `.jpeg` | `image/jpeg` |
| | `.png` | `image/png` |
| | `.gif` | `image/gif` |
| | `.webp` | `image/webp` |
| | `.bmp` | `image/bmp` |
| **文档**（≤100MB） | `.pdf` | `application/pdf` |
| | `.doc` | `application/msword` |
| | `.docx` | `application/vnd.openxmlformats-officedocument.wordprocessingml.document` |
| | `.xls` | `application/vnd.ms-excel` |
| | `.xlsx` | `application/vnd.openxmlformats-officedocument.spreadsheetml.sheet` |
| | `.ppt` | `application/vnd.ms-powerpoint` |
| | `.pptx` | `application/vnd.openxmlformats-officedocument.presentationml.presentation` |
| | `.rtf` | `application/rtf` |
| | `.txt` | `text/plain` |
| | `.md` | `text/markdown` |
| | `.csv` | `text/csv` |
| **压缩包**（≤100MB） | `.zip` | `application/zip` |
| | `.7z` | `application/x-7z-compressed` |
| | `.rar` | `application/vnd.rar` |

> **公告附件 / 班费凭据**用的是一份**更小的独立白名单**（源码各自维护）：
> 图片 `jpg/jpeg/png/gif/webp`；文档 `pdf/doc/docx/xls/xlsx/ppt/pptx/txt/md`；压缩包 `zip/7z/rar`。
> **没有** `.bmp`、`.rtf`、`.csv`。
> **作业附件**（`routes/misc.rs`）的白名单最全，含 `.bmp` / `.rtf` / `.csv`。

### 6.3 内容魔数白名单（与扩展名白名单取交集）

扩展名通过**不等于**放行——服务端还会按**文件内容魔数**再校验一次，两者都过才放行：

| 扩展名 | 要求的文件头 |
|---|---|
| `.png` | `89 50 4E 47 0D 0A 1A 0A` |
| `.jpg` / `.jpeg` | `FF D8 FF` |
| `.gif` | `GIF87a` 或 `GIF89a` |
| `.webp` | `RIFF` … `WEBP`（偏移 8） |
| `.bmp` | `BM` |
| `.pdf` | `%PDF-` |
| `.doc` / `.xls` / `.ppt` | `D0 CF 11 E0 A1 B1 1A E1`（OLE2 复合文档） |
| `.rtf` | `{\\rtf` |
| `.txt` / `.csv` / `.md` | 前 8KB **不含 NUL 字节**（不强制 UTF-8，GBK 文本仍是合法附件） |
| `.zip` | `PK\x03\x04` / `PK\x05\x06` / `PK\x07\x08` |
| `.7z` | `37 7A BC AF 27 1C` |
| `.rar` | `Rar!\x1A\x07` |
| `.docx` | ZIP 头 **且**中央目录里同时有 `[Content_Types].xml` 与 `word/document.xml` |
| `.xlsx` | ZIP 头 **且**中央目录里同时有 `[Content_Types].xml` 与 `xl/workbook.xml` |
| `.pptx` | ZIP 头 **且**中央目录里同时有 `[Content_Types].xml` 与 `ppt/presentation.xml` |

**一律拒绝**：`.svg`（扩展名是 SVG 直接拒；内容是 SVG 根元素也拒——SVG 可内联脚本）。
错误文案：`文件内容与类型不符（文件头或容器内容不是该类型）` /
`文件内容与类型不符（SVG 文件不允许上传，可能内联脚本）`。

> ZIP 中央目录检查**不解压文件内容**（避免上传时的压缩炸弹在检查阶段被放大）。

### 6.4 附件对象结构

```json
{
  "id": "abc123xyz",
  "file": "abc123xyz.png",
  "kind": "image",
  "mime": "image/png",
  "name": "图片.png",
  "size": 12345,
  "by": "李四",
  "at": "2026/9/25 08:00:00",
  "expiresAt": "2026-09-28"
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | string | 附件 id（base36 时间戳 + 5 位随机） |
| `file` | string | 磁盘文件名（`{id}{ext}`） |
| `kind` | string | `image` / `doc` / `other` |
| `mime` | string | |
| `name` | string | 显示名，≤80 字符 |
| `size` | int | 字节数 |
| `by` | string | 上传人显示名 |
| `at` | string | 上传时间 `YYYY/M/D HH:mm:ss` |
| `expiresAt` | string | `YYYY-MM-DD`，或 `never` 表示永不过期 |

### 6.5 请求体限额

| 场景 | 限额 |
|---|---|
| 作业附件（multipart） | 请求体 ≤ **110MB**（100MB 文件 + 10MB 表单开销） |
| 作业附件（base64 JSON） | 请求体 ≤ **24MB** |
| 公告附件（multipart） | 请求体 ≤ **110MB** |
| 班费凭据（multipart） | 请求体 ≤ **10MB + 256KB** |
| 头像（multipart） | 请求体 ≤ **2MB**（文件本体 ≤1MB） |
| 普通表单文本字段 | ≤ **64KB** |

> 限额是**双层**的：先预检 `Content-Length`（多个 `Content-Length` 头不一致 →
> 400 `Content-Length 不一致`），再用流式 `Limited` 包住 Body 累计实际字节
> ——**chunked 上传绕不过**。

### 6.6 目录穿越防护

所有附件下载接口都会：

1. `canonicalize` 上传目录与目标文件；
2. 要求目标文件解析后仍在上传目录内；
3. 解析失败（文件已丢失）一律 404 `文件已丢失`，**不回退到原始路径**。

---

## 7. 并发与一致性：revision 乐观锁

系统里有**两层版本号**，不要混用：

| 名称 | 范围 | 含义 |
|---|---|---|
| `revision` | 全局 | 每次**成功的写事务提交**后 +1。用于「数据有没有整体变化」的判断 |
| `rev` | 单条资源 | 作业条目 / 课表的版本号，每次保存成功 +1。用于「这条资源有没有被别人改过」 |

### 7.1 全局游标 `revision`

- 存储位置：数据库顶层 `revision` 字段（旧数据没有该键 → 0）。
- 递增规则：**只有内容真的变了才推进**——409 冲突、幂等写入、业务失败都不会让游标空转。
  溢出（`i64::MAX`）时拒绝写入并回滚。
- 读取途径：
  - `GET /api/sync` → `{"revision": N}`
  - `GET /api/memo` → 响应体里的 `revision`
  - `POST /api/memo` / `PUT /api/timetable` 等写接口的响应里也带 `revision`
  - WebSocket 广播事件的 `revision` 字段

### 7.2 单条乐观锁（`rev`）

**参与乐观锁的接口只有 3 个：**

| 接口 | `rev` 含义 | 冲突文案 |
|---|---|---|
| `POST /api/memo` | 该 `日期+学科` 条目的版本号（`memos[学科].rev`） | `其他设备已更新了这条作业，请刷新后重试` |
| `POST /api/memo-history/restore` | 同上 | 同上 |
| `PUT /api/timetable` | 课表版本号（`GET /api/timetable` 的 `rev`） | `其他设备已更新了课表，请刷新后重试` |

### 7.3 客户端如何提交

`rev` **是可选字段**：

- **不带 `rev`** → 服务端**不校验**（兼容旧客户端），直接覆盖写入。
- **带 `rev`** → 服务端在**写锁内**与当前存储值比对：
  - 相等 → 写入成功，`rev` 变为 `原值 + 1`（新建的条目 `rev` 为 1）。
  - 不等 → **409**，且**不写入任何数据**。

推荐做法：**始终携带 `rev`**（从最近一次 `GET /api/memo` / `GET /api/timetable` 的响应里取）。

### 7.4 冲突响应结构

```http
HTTP/1.1 409 Conflict
Content-Type: application/json; charset=utf-8
```

```json
{
  "error": "其他设备已更新了这条作业，请刷新后重试",
  "conflict": true,
  "rev": 5,
  "revision": 1240
}
```

| 字段 | 类型 | 说明 |
|---|---|---|
| `error` | string | 冲突文案 |
| `conflict` | bool | 恒为 `true`，便于客户端快速识别 |
| `rev` | int | **服务端当前的版本号**——客户端应当用它（或重新 GET 后的值）作为下一次提交的新 `rev` |
| `revision` | int | 冲突发生时的全局游标 |

### 7.5 重试建议

1. 收到 409 → **重新 GET** 目标资源（`GET /api/memo?date=…` 或 `GET /api/timetable`）；
2. 把最新的 `rev` 带上，并让用户确认内容（**不要静默覆盖别人的修改**）；
3. 重新提交；仍冲突则提示用户「有人在同时编辑」。

> 课表保存成功后会**清理失效换课**（引用不到时段的换课会被删除），
> 响应里的 `removedSwaps` 给出清理条数。

### 7.6 其它并发约定

- **名额 / 报名 / 投票**等「先查再写」的业务，判定与写入放在**同一把写锁**内完成，
  避免两个并发请求同时通过「还没满」的检查。
- **留言墙 / 回复限流**同理：判定与写入在同一把写锁内。
- 悄悄话删除默认是**消息级软删除**（`deletedBy`），双方都删过才物理清除。

---

## 8. 实时通道：WebSocket

### 8.1 握手

| 项 | 值 |
|---|---|
| 路径 | `GET /ws`（HTTP Upgrade） |
| 协议 | `ws://` / `wss://` |
| 鉴权 | **不强制登录**；认人靠握手请求里的 `Cookie: session=<token>` |
| 广播范围 | **只发给已登录的连接**；未登录连接不断开，但收不到任何内容（方便登录后复用同一条连接） |

```
GET /ws HTTP/1.1
Host: school.example.com
Upgrade: websocket
Connection: Upgrade
Sec-WebSocket-Key: <随机>
Sec-WebSocket-Version: 13
Cookie: session=<token>
```

### 8.2 消息格式

- 服务端 → 客户端：**纯 JSON 文本帧**，事件对象自带 `type` 字段。
- 客户端 → 服务端：**服务端不读业务内容**，只识别一种：
  - `{"type":"ping"}` → 服务端回 `{"type":"pong","revision":<当前全局游标>}`；
  - 其它内容一律忽略；收到 `Close` 帧则断开。

```
C→S: {"type":"ping"}
S→C: {"type":"pong","revision":1240}
```

> `pong` 带全局游标，客户端**不用再额外发一次 `GET /api/sync`** 就能知道数据变没变。

### 8.3 事件类型

| `type` | 触发场景 | 额外字段 |
|---|---|---|
| `memo-override` | 设置或清除作业默认显示日期，首页重新请求 `/api/today` | `revision` |
| `memo-update` | 作业内容或作业附件发生变化 | `date`、`subject`、`by`、`revision` |
| `announcement` | 公告增删或附件变化 | `revision` |
| `wall` | 留言墙发帖 / 回复 / 删除 | `revision` |
| `vote` | 投票发起 / 投票 / 删除 | `revision` |
| `activities` | 活动增删改 / 报名退出 | `revision` |
| `funds` | 班费记录或凭据变化 | `revision` |
| `finance` | 赞助收支变化 | `revision` |
| `timetable` | 课表或换课变化 | `revision` |
| `duty` | 值日表变化 | `revision` |
| `holidays` | 假期表变化 | `revision` |
| `longhw` | 长作业增删改 | `revision` |
| `birthday` | 生日祝福变化 | `revision` |
| `countdown` | 倒计时变化 | `revision` |
| `home-layout` | 主页布局变化 | `revision` |
| `positions` | 职位名额变化 | `revision` |
| `dino-score` | 提交 Dino 成绩 | `revision` |
| `dm` | 悄悄话投递（**定向**发给收件人） | `thread`、`fromName`、`preview`、`at`、`revision` |
| `homework-done` | 打勾状态变化（**定向**发给本人） | `date`、`by`、`revision` |
| `pong` | 对客户端 `ping` 的响应 | `revision` |

> `broadcast` 产生的事件是**全员广播**（只发给已登录连接）；
> `dm` 与 `homework-done` 是**定向推送**（只发给指定用户的所有连接）。

### 8.4 连接生命周期

- 每条连接的发送队列容量 **64**；队列满时**丢弃该条**（不阻塞广播）。
- 用户**登出**或会话失效时，服务端会**断开该用户的全部连接**——
  否则共用电脑时下一位同学会继续收到前一个人的班级动态提醒。
- 在线人数按**去重后的用户数**统计。

---

## 9. 源码未定义 / 待确认条目

以下条目在源码中找不到明确依据，对接时请勿依赖：

1. **`RequirePermOf<MIN, P>` 与 `PermNotices` / `PermSchedule` / `PermClientSettings`**：
   类型与标记已在 `crates/memo-server/src/auth.rs` 定义，但**没有任何路由使用它们**。
   因此 `manage_notices` / `manage_schedule` / `manage_client_settings` 三个权限点
   **当前不对应任何接口的准入判定**，只能通过 `POST /api/admin/set-perms` 授予并在
   `perms` 字段回显。同理，`PermDuty` 标记类型也未被引用
   （值日表走的是写死了 `duty` 的 `RequirePerm<1>`）。

2. **`GET /api/wall/{id}`（留言详情）**：
   `routes/wall.rs` 的函数注释写着「`routes/mod.rs` 里还没挂这条路由；等路由补上即可直接用」，
   并给该函数加了 `#[allow(dead_code)]`；但 `routes/mod.rs` **实际已经注册**了这条路由。
   本文档按路由表（`mod.rs`）为准，把它当作**已上线**接口。

3. **`GET /api/users/{id}/profile` 的 `since` 字段**：恒为空串
   ——源码没有实现「好友时长」。

4. **`GET /api/friends` 的 `requests` 字段**：恒为空数组
   ——「好友申请」功能尚未实现。

5. **`POST /api/admin/astrbot-sessions/clean` 的响应结构**：
   源码只回传上游响应解析出的结果，没有稳定的字段契约。

6. **时间字段格式不统一**：
   `created_at` / `last_edit_time` / `at` 用**本地墙上时间** `YYYY/M/D HH:mm:ss`
   （月日不补零），`updatedAt` / `reportedAt` / `expires_at`（部分）用 **ISO 8601 UTC**。
   排序请一律用 id，**不要用这些时间字符串**。

7. **`GET /api/admin/logs` 对非电教委员超管返回 503**（附 `maintenance: true`）而非 403，
   与其它「按职位判定」的接口不一致——源码注释说明这是刻意为之（与旧版一致）。

8. **公告对象的 `created_at` 字段是 snake_case**，
   而同一个对象里的其它键（`expiresAt`、`createdBy`、`attachments`）是 camelCase。

9. **附件的 `expiresAt` 语义随附件来源不同**：作业附件是**具体日期**（默认 +3 天），
   公告附件与班费凭据是 `never`。客户端判断过期时需兼容两种取值。

10. **`GET /api/announcements` 会物理删除过期公告**（并清理附件文件），
    这是一次**有副作用的 GET**，不是纯读。

11. **`GET /api/memo` 的 `memos` 值对象的键名是 snake_case**
    （`content` / `last_editor` / `last_edit_time` / `attachments` / `rev`），
    与 `PublicUser` 的 camelCase 约定不同。

12. **外部法定节假日数据源的域名**：源码常量 `HOLIDAY_API` 指向一个第三方接口
    （形如 `https://<第三方节假日接口域名>/api/holiday/year/{年份}`），
    服务端会**真的**去请求它；其可用性不由本服务保证。

13. **`GET /api/weather` 的成功载荷字段**是上游接口返回内容的**原样透传**，
    除 `ok` / `city` / `lat` / `lon` / `cached` / `stale` 之外的字段
    **源码未定义**具体结构。

14. **`GET /api/backups` 的 `dir` 字段**返回服务器上的备份目录**绝对路径**。
    这是后端内部的运维信息，客户端一般不应展示给普通用户。

15. **`GET /api/admin/syslog` 的 `path` 字段**同样返回服务器上的绝对路径，
    且 `PUT /api/admin/syslog` 会写入该路径——两端都受白名单约束（见 §5.13）。

---

## 10. 变更记录

### 10.1 v3.6.30 —— 本次重写

本次是**整篇替换**：旧文档描述的是早已下线的 Node/Express **v2.37** 实现，
新版按 Rust/Axum 当前代码逐条取证重写。

**结构性变化**

| 项 | 旧文档（v2.37 / Node+Express） | 新文档（v3.6.30 / Rust+axum） |
|---|---|---|
| 路由数量 | 以 `server.js` 行号索引 | **147 条 HTTP 路由 + 1 个 WebSocket 端点**，按业务域分节 |
| 文档体量 | 约 104KB，混合「代码行号 + 散文」 | 统一为「方法/路径 + 权限 + 参数 + 响应 + 错误」五段式 |
| 中间件模型 | Express `app.use` 顺序 | axum `layer` 栈（外→内），并给出实际顺序 |
| 错误处理 | Express 全局错误中间件 + multer 特例 | 统一 `ApiError` 类型，渲染成固定 JSON 形状 |
| 存储 | `store.json`（单文件 JSON） | SQLite（备份文件名为 `classmemo-*.sqlite3`） |
| 权限模型 | `requireUser` / `requireLevel` / `requirePerm` / `requireElecAdmin`（运行时函数） | **编译期类型守卫**：`RequireUser` / `RequireLevel<N>` / `RequirePerm<N>` / `RequireElecAdmin` |
| 权限点 | 仅 `duty` | 登记 4 个（`duty` / `manage_notices` / `manage_schedule` / `manage_client_settings`），其中仅 `duty` 参与准入判定 |

**新增（旧文档中不存在）**

| 内容 | 位置 |
|---|---|
| **revision 全局游标**机制（写事务提交后 +1，空转不递增） | [§7.1](#71-全局游标-revision) |
| **单条乐观锁**（`POST /api/memo` / `POST /api/memo-history/restore` / `PUT /api/timetable`）与 409 冲突结构 | [§7](#7-并发与一致性revision-乐观锁) |
| **附件内容魔数白名单**（扩展名 + 文件头双重校验；SVG 一律拒绝；OOXML 检查 ZIP 中央目录） | [§6.3](#63-内容魔数白名单与扩展名白名单取交集) |
| **上传双层限额**（Content-Length 预检 + 流式累计，chunked 绕不过） | [§6.5](#65-请求体限额) |
| **CSRF / 同源校验**规则（含微信 WebView 放行、端口归一） | [§3.3](#33-csrf--同源校验) |
| **安全响应头全集**（含 CSP、HSTS、Permissions-Policy） | [§3.2](#32-安全响应头) |
| **登录限流**（按账号、退避、10 分钟锁定） | [§3.5](#35-限流) |
| **ETag / `If-None-Match` 条件请求**（304） | [§3.4](#34-缓存策略) |
| **悄悄话端到端加密**（AES-256-GCM 信封、密钥缺失时拒绝写入并返回 503） | [§5.6](#56-悄悄话) |
| **Dino 排行榜**（个人最佳 + 班级累计总分） | [§5.17](#517-dino-排行榜) |
| **投票模块** | [§5.7](#57-投票) |
| **活动接龙**（性别限制、名额、踢人、结束/重开） | [§5.9](#59-活动接龙) |
| **专项权限点的后台管理**（`POST /api/admin/set-perms`） | [§5.13](#513-后台管理) |
| **AI 助手代理**（AstrBot / OpenAI 兼容、SSE 帧协议、每日配额） | [§5.14](#514-ai-助手) |
| **作业附件到期时间调整**（`PATCH /api/attachments/...`） | [§5.16](#516-作业附件) |
| **好友 / 生日 / 头像**等社交接口 | [§5.10](#510-好友与个人资料) ~ [§5.12](#512-我的设置与头像) |
| **长作业 CRUD** | [§5.2](#52-备忘录与作业) |
| **统一 409 冲突包络**（`conflict` / `rev` / `revision`） | [§7.4](#74-冲突响应结构) |
| **WebSocket 事件类型全表**（19 种） | [§8.3](#83-事件类型) |

**语义变更（旧文档描述的旧行为已不再成立）**

| 项 | 变化 |
|---|---|
| 登录门禁白名单 | 旧版有 `ASSET_EXT` 资源扩展名豁免；新版**没有**该豁免（页面与静态资源本就不在 `/api/` 下） |
| 公告创建权限 | 旧版可由管理员创建；新版**仅超管** |
| 错误响应形状 | 旧版部分接口返回 HTML 500（Express finalhandler）；新版**一律 JSON** |
| 日志查看 | 旧版按等级；新版**按职位**（仅电教委员），且非电教委员超管返回 **503** 而非 403 |
| 悄悄话 | 旧版明文存储；新版**磁盘上是密文**，密钥缺失时拒绝写入（503），不留明文 |
| 附件类型 | 旧版由 multer 限制；新版**扩展名 + 魔数双重白名单**，并新增 `.bmp` / `.rtf` / `.csv` |
| 作业附件到期 | 旧版无到期概念；新版默认 **上传日起 3 天**到期 |
| 留言墙限流 | 旧版按 IP；新版**按账号**（30 秒 / 20 秒），判定与写入同锁 |
| 备份文件 | 旧版 `store-YYYY-MM-DD.json`；新版 `classmemo-YYYY-MM-DD.sqlite3`（另有 `classmemo-manual-*`） |
| `/api/memo` 的版本号 | 旧版无此字段；新版返回全局游标 `revision`，且每科还带独立 `rev` |

**清理（本次删除的旧文档内容）**

- 旧版按 **Node 源码行号**（如 `server.js:163-170`）的全部索引；
- 旧版 `server.js` / `store.js` / `auth.js` / `message-crypto.js` 等
  **已删除模块**的描述；
- 旧版端口（3000）、测试端口（3220）、`TEST_PUBLIC_DIR` 等**已废弃**的环境变量说明；
- 旧版 `multer` / `express.json` / `cookieParser` 等**已不再使用**的中间件细节。

### 10.2 后续维护约定

- 新增 / 修改路由时，**必须同步更新本文档**；
- 权限标注必须与源码的 extractor **逐字对应**（不要写「管理员以上」这种模糊描述
  ——源码用的是 `RequirePerm<1>` 时应写「管理员+，**或**持 `duty` 权限点」）；
- 新增错误文案时，本文档的「错误」表应与源码里的字面量**完全一致**（前端会按文案做判断）。





