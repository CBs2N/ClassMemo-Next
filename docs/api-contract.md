# ClassMemo API 契约规格（Node/Express → Rust/Axum 重写依据）

> 来源：`ClassMemo/memo-app/server.js`（4990 行，`wc -l` 报 4801 因末行无换行）
> 配套模块：`store.js`（864 行）、`auth.js`（48 行）、`memo.js`（178 行）、`swaps.js`（93 行）、
> `positions.js`（37 行）、`message-crypto.js`（130 行）、`config.js`（16 行）、
> `accounts.js`（15 行）、`public/js/timetable-rules.js`（158 行）
> 版本：`config.VERSION = 'v2.37'`；`PORT` 默认 3000；`SESSION_DAYS = 30`；`DAILY_RESET_HOUR = 8`
>
> 本文档只描述**对外契约**（HTTP / WebSocket / 存储形状）。行号一律指 `server.js`（除特别标注）。

---

## 1. 引导流程与中间件顺序（Bootstrap & middleware order）

注册顺序即执行顺序。Express 按注册先后匹配，**先注册先命中**。

| # | 行号 | 注册内容 | 目的 / 精确行为 | 配置 & 环境变量 |
|---|---|---|---|---|
| 1 | 27–33 | `app.use((req,res,next)=>{...})` 安全响应头 | 设置 4 个响应头后 `next()`：`X-Content-Type-Options: nosniff`、`X-Frame-Options: SAMEORIGIN`、`Referrer-Policy: no-referrer`、`Permissions-Policy: camera=(), microphone=(), geolocation=()`。**无 CSP**（页面有内联脚本/样式）。 | 无 |
| 2 | 34 | `app.use(express.json({ limit: '12mb' }))` | 解析 JSON body，上限 **12mb**。注释明确：附件已改 multer 直传，此上限仅为兼容旧版页面的 base64 上传（灰度期）。**JSON 解析失败（body-parser）会在第 4 步被 multer 错误中间件跳过（不是 MulterError）→ 落到 Express 默认错误处理器，返回 `err.status`（400）的 HTML。** | 无 |
| 3 | 35 | `app.use(cookieParser())` | 填充 `req.cookies`。必须早于登录门禁（第 5 步）和 `currentUser()`（229 行）。 | 无 |
| 4 | 69–81 | `app.get('/downloads/latest.json', ...)` | **非 `/api/` 路由**。必须在 `express.static`（第 8 步）**之前**注册，否则静态目录里残留的旧 `latest.json`（1.1.1）会被 static 先吐出去，旧客户端永远收不到更新提示。响应：`Cache-Control: no-cache`，JSON 键：`version`、`date`、`installer`、`portable`、`installerSize`、`portableSize`、`notes`（`notes` 按 `\n` 切分、trim、过滤空行后的**数组**；无 notes 时为 `[]`）。数据源 = `store.getSettings().clientDownload` 经 `downloadInfo()` 清洗（各字段 trim + 长度截断：version≤32、date≤10、installerUrl≤500、installerSize≤24、installerCode≤32、portableUrl≤500、portableSize≤24、portableCode≤32、notes≤1000、updatedAt≤40、updatedBy≤40）。 | 读 `settings.clientDownload` |
| 5 | 163–170 | **登录门禁中间件**（匿名 `app.use`） | 见下方详解。必须在 static 之前。 | 无 |
| 6 | 176–179 | `app.use(...)` 页面 no-cache | 路径匹配 `/\.html?$/i` 或等于 `/` 时设置 `Cache-Control: no-cache`。HTML 资源 URL 带 `?v=版本号`（`tools/stamp-assets.js`）以强制刷新。 | 无 |
| 7 | 190–196 | `app.use(...)` no-store | 路径命中 `NO_STORE_PATHS`（见下）时设置 `Cache-Control: no-store, no-cache, must-revalidate` 与 `Pragma: no-cache`。匹配规则：`req.path === p \|\| req.path.startsWith(p)`（**前缀匹配**，故 `/api/messages/xxx`、`/api/wall/123` 都会被覆盖）。`NO_STORE_PATHS = ['/api/messages', '/api/messages/', '/api/admin/dm-reports', '/api/wall']`。理由：响应含聊天正文；`/api/wall` 加入是因为旧浏览器/代理缓存 GET 会导致新留言"不显示"。 | 无 |
| 8 | 198 | `app.use(express.static(path.join(__dirname, 'public')))` | **静态资源挂载点 = `<memo-app>/public`，挂在根路径 `/`**。命中文件则直接返回（不进后续路由）；未命中 → `next()`，API 路由照常生效。 | `__dirname` |
| 9 | 2161–2168 | **错误处理中间件** `app.use((err,req,res,next)=>{...})` | 见下方"错误处理中间件"详解。**注册在全文件中部**，其后注册的所有路由**绕过**它。 | 无 |
| 10 | 4967–4981 | 测试实例（可选） | 若 `TEST_PUBLIC_DIR`（默认 `../memo-app-test`）存在，另起 `express()`：先 `express.static(TEST_PUBLIC_DIR)`，再 `app.use(app)`；端口 `TEST_PORT`（默认 3220），监听 `0.0.0.0`。 | `TEST_PUBLIC_DIR`、`TEST_PORT` |
| 11 | 4983–4987 | `server.listen(config.PORT, '0.0.0.0')` | 主 HTTP 监听。 | `PORT` |
| 12 | 4989–4990 | `process.on('SIGINT'/'SIGTERM')` → `process.exit(0)` | 退出即杀。 | — |

### 1.1 登录门禁中间件（163–170）精确语义

```js
const PUBLIC_API = new Set([
  '/api/login', '/api/logout', '/api/me', '/api/meta',
  '/api/client-endpoint', '/api/client-download',
]);
const ASSET_EXT = /\.(css|js|mjs|png|jpe?g|gif|svg|ico|webp|woff2?|ttf|eot|map)$/i;
app.use((req, res, next) => {
  if (!req.path.startsWith('/api/')) return next();   // 页面与静态资源交给 static
  if (PUBLIC_API.has(req.path)) return next();
  if (ASSET_EXT.test(req.path)) return next();
  if (currentUser(req)) return next();
  res.status(401).json({ error: '请先登录后再使用', needLogin: true });
});
```

- **白名单（精确 6 条）**：`/api/login`、`/api/logout`、`/api/me`、`/api/meta`、`/api/client-endpoint`、`/api/client-download`。
- **白名单理由**：登录本身；`/api/me` 未登录返回 `{user:null}` 而不是 401（客户端靠它判登录态）；`/api/meta`、`/api/client-endpoint`、`/api/client-download` 客户端**登录前**要检查更新、拿下载地址，拦了就无法自我升级。
- **资源扩展名豁免**：`ASSET_EXT`（css/js/mjs/png/jpg/jpeg/gif/svg/ico/webp/woff/woff2/ttf/eot/map），仅在 `/api/` 前缀下生效。
- **精确 401 响应体**：`{"error":"请先登录后再使用","needLogin":true}`，`Content-Type: application/json; charset=utf-8`。`needLogin` 用于让前端把"没登录"和"接口出错"分开（前者弹登录框，后者弹错误提示）。
- 用 401 而非 302，是为了保住原始地址（登录完仍停在原来那一页）。
- **注意**：`/api/weather`、`/api/timetable`、`/api/announcements`、`/api/duty`、`/api/holidays`、`/api/stats`、`/api/memo` 等"逻辑上公开"的接口**没有**进白名单 → 未登录一律被门禁拦成 401。

### 1.2 鉴权中间件族（231–295）精确语义

```js
function currentUser(req) { return auth.getUserByToken(req.cookies.session); }   // 229
```

- `auth.getUserByToken(token)`（`auth.js:29`）：token 为空 → `null`；查不到会话 → `null`；`expires_at` 已过期 → 删除会话并返回 `null`；否则返回 `store.getUserById(s.user_id)`。

**`requireUser`**（231–235）
- 无会话 → `401` `{"error":"未登录"}`
- 成功 → `req.user = u`（**完整用户对象**，`store.js` 里的原始记录，含 `password_hash`、`pwdAt` 等），`next()`。

**`requireLevel(min)`**（236–243）
- 无会话 → `401` `{"error":"未登录"}`
- `(u.role_level || 0) < min` → `403` `{"error":"权限不足"}`
- 成功 → `req.user = u`，`next()`。

**`requirePerm(perm, minLevel)`**（277–284）
- 无会话 → `401` `{"error":"未登录"}`
- 判定：`(u.role_level || 0) >= (minLevel || 0) **||** userPerms(u).includes(perm)` → 放行并 `req.user = u`
- 否则 → `403` `{"error":"权限不足"}`
- `userPerms(u)`（269–276）：把 `position` 与 `position2` 两个职位在 `POSITIONS` 里定义的 `perms` 数组取**并集**（与等级无关、实时推导、不落库）。当前只有 `'劳动委员'` 定义了 `perms: ['duty']`。
- 唯一使用点：`requirePerm('duty', 1)`（2427、2440）——等级≥1（管理员及以上）**或**职位含 `duty` 权限点（劳动委员，level 0）都可编辑值日表。

**`requireElecAdmin(feature)`**（287–295）
- 无会话 → `401` `{"error":"未登录"}`
- `!hasPosition(u, '电教委员')` → `403` **`{"error":"权限不足：${feature}仅电教委员可访问"}`**
- `feature` 标签实际取值：`'天气设置'`、`'客户端下载配置'`、`'主页布局'`、`'职位名额'`、`'悄悄话管理'`、`'匿名代号'`、`'AI 管理'`。
- **按职位判定而非等级**：电教委员可能是 level 1（`positions.js` 里实际是 level 2，但语义如此），班主任是 level 2，用等级拦不住。
- `hasPosition(u,p)`（259）= `positionList(u).indexOf(p) >= 0`；`positionList`（252–258）= `[position] + (position2 && position2 !== position ? [position2] : [])`。

### 1.3 错误处理中间件（2161–2168）

```js
app.use((err, req, res, next) => {
  if (err instanceof multer.MulterError) {
    if (req.file) { try { fs.unlinkSync(req.file.path); } catch (_) {} }
    const msg = err.code === 'LIMIT_FILE_SIZE'
      ? '文件过大（图片 ≤10MB，文档/压缩包 ≤100MB）'
      : `上传失败：${err.code}`;
    return res.status(413).json({ error: msg });
  }
  next(err);
});
```

- 只处理 **multer 错误**（4 参签名 = Express 错误中间件）。
- 精确错误体：`{"error":"文件过大（图片 ≤10MB，文档/压缩包 ≤100MB）"}`（`LIMIT_FILE_SIZE`）或 `{"error":"上传失败：<err.code>"}`，状态码固定 **413**。
- 非 multer 错误 → `next(err)`。
- **关键约束**：Express 的错误中间件只捕获**它自己之前注册的层**抛出的错误。该中间件位于 2161 行，因此其**之前**注册的路由（`/api/announcements/:id/attachments` 1087、`/api/funds/:id/attachments` 1653、`/api/attachments` 2100、以及全部更早的路由）受它保护；而**2169 行之后注册的所有路由**（`/api/admin/users/:id` 2226 起，一直到 `/api/profile` 4872）一旦抛错，**绕过它**，直接落到 Express 内置 finalhandler → **HTML** 格式的 500 响应（`Content-Type: text/html`）。Rust 重写若把错误处理放到末尾，需复刻这一"前半段 JSON、后半段 HTML"的不对称，或统一为 JSON（推荐但会改变契约）。文件末尾**没有**兜底错误中间件。

---

## 2. 认证与会话模型

### 2.1 Cookie

| 项 | 值 |
|---|---|
| Cookie 名 | `session` |
| 值 | `auth.genToken()` = `crypto.randomBytes(32).toString('hex')`（64 位十六进制） |
| `httpOnly` | `true` |
| `sameSite` | `'lax'` |
| `maxAge` | `config.SESSION_DAYS * 86400000` = **30 天 = 2592000000 ms** |
| `path` | **未显式指定** → Express 默认 `'/'` |
| `secure` | 登录/首次设置时 `isHttps(req)`；**改密码与改用户名时未设置**（见下） |

`isHttps(req)`（224–227）：`String(req.headers['x-forwarded-proto'] || req.protocol || 'http').split(',')[0].trim() === 'https'`（Nginx 反代场景靠 `X-Forwarded-Proto`）。

> **不一致点（必须照抄，否则线上行为会变）**：
> - 445（`/api/login`）、524（`/api/complete-setup`）：`res.cookie('session', token, { httpOnly:true, maxAge:…, sameSite:'lax', secure: isHttps(req) })`
> - 4866（`/api/change-password`）、4885（`/api/profile`）：`res.cookie('session', token, { httpOnly:true, maxAge:…, sameSite:'lax' })` —— **没有 `secure`**。
> - 455（`/api/logout`）：`res.clearCookie('session')`（Express 默认 `{ path:'/', httpOnly:true, sameSite:undefined, secure:undefined }`）。
>
> 注意 `clearCookie` 与 `set-cookie` 的属性不完全匹配时，浏览器可能不删 cookie；Rust 实现需保持 `path:'/'` 一致。

### 2.2 会话存储（`store.js`）

- 集合：`db.sessions`，元素 `{ token, user_id, created_at, expires_at }`。
- `created_at` = `new Date().toLocaleString('zh-CN', { hour12:false })`（形如 `2026/9/5 20:41:08`，**月日不补零**）。
- `expires_at` = `new Date(Date.now() + 30*86400000).toISOString()`（ISO 8601）。
- 过期会话在 `getUserByToken` 命中时**顺手删除**。
- `destroyUserSessions(userId)` 在改密码、改用户名、重置账号、首次设置完成时调用。

### 2.3 `req.user` 与对外用户对象（`pubUser`，201–220）

`req.user` = store 中的**原始用户记录**（含 `password_hash`、`pwdAt`、`friends`、`blocked`、`annSeen`、`anonCodeHistory` 等内部字段），**只在服务端使用**。

对外统一经 `pubUser(u)` 脱敏，精确键集合（17 个）：

```json
{
  "id": 1,
  "username": "zhangsan12",
  "displayName": "张三",
  "studentId": "12",
  "roleLevel": 1,
  "position": "班长",
  "position2": "",
  "firstLogin": false,
  "gender": "male",
  "nickname": "",
  "nicknameWall": false,
  "nicknameDM": false,
  "birthday": "09-26",
  "signature": "",
  "showSignature": true,
  "showBirthday": false,
  "anonCode": "K7",
  "perms": ["duty"]
}
```

规则：
- `position2`：`u.position2 || ''`。
- `firstLogin`：`!!u.first_login`（布尔）。
- `gender`：`u.gender || ''`。
- `showSignature`：`u.showSignature !== false` → **默认 true**（写签名就是给人看的）。
- `showBirthday`：`!!u.showBirthday` → **默认 false**（生日属隐私；此开关**不影响生日当天的看板**）。
- `birthday`：只存 `MM-DD`，**无年份**。
- `perms`：`userPerms(u)`（职位权限点并集，数组）。
- `pubUser(null)` → `null`。

### 2.4 `level` / `role` / `position` / `position2` 语义

- **`role_level`（对外名 `roleLevel`）**：`0`=普通用户、`1`=管理员、`2`=超级管理员。来源 = `levelOfPositions(position, position2)`，**落库时算好**；后台删除/修改权限时会按职位再复核一次，避免陈旧等级绕过保护。`POSITIONS` 中：`班主任`、`电教委员` level 2，`班长`/`团支书`/`学习委员`/`生活委员`/各科课代表 level 1，`劳动委员` level 0（但带 `perms:['duty']`），`我不是以上职位` level 0。
- **`position`**（主职位）：可空（`null`）。首次登录选定时确定；之后只有超管 `/api/admin/set-role` 能改；`/api/admin/reset-user` 会把 `position` 置 `null`。
- **`position2`**（第二职位，可空）：**选填**；权限取**并集** —— 等级取两者中高的；专项权限点两边都算；"按职位判定"的功能（电教委员专属）两边都认。
- **名额**：`POSITIONS[p].limit` 是默认值；`settings.positionLimits` 只存被改过的值（**补丁语义**）。合并入口唯一：`effectiveLimits()`（323–332）。发给前端时 `Infinity` 转 `null`（`limitsForClient`，336–343）—— `null` 只表示"不限名额"。`POSITION_LIMIT_MIN = 1`、`POSITION_LIMIT_MAX = 999`。
- **占用人数**：`store.countByPosition(position)`（`store.js:561`）= `users.filter(u => !u.first_login && (u.position===position || u.position2===position)).length` —— **两个职位都算**，且**只算已完成首次登录的人**。
- **前端辅助**：等级与权限点判断互补 —— `roleText(level)`（`public/js/common.js:428`）、`hasPerm(user, perm)`（同文件 433）= `roleLevel>=1 || perms.includes(perm)`。

### 2.5 `first_login` 语义

- 存储值 `first_login`：`1` = 未完成初始设置（新建账号时置 `1`，`/api/admin/reset-user` 也置回 `1`）；`0` = 已完成。
- **必须完成初始设置**（选职位 + 改密码）才能进入：`/api/complete-setup`（504）要求 `u.first_login` 为真，否则 `400 {"error":"该账号已完成初始设置"}`。
- `/api/positions`（530）在 `first_login` 为假时返回 `{"positions":[]}`。
- `countByPosition` **跳过** `first_login` 为真的人（还没占职位名额）。
- 社交功能（`/api/messages/contacts`、`/api/friends`、`/api/users/search`）**排除** `first_login` 为真的人。
- 对外字段名 `firstLogin`（布尔）。

### 2.6 `/api/login` 完整契约（423–450）

**请求**：`POST /api/login`，JSON body `{ username: string, password: string }`
- `username` → `String(body.username || '').trim().toLowerCase()`。
- `password` → `body.password || ''`（**不做 trim**，原样比较）。

**成功**：`200`，`{"ok":true,"firstLogin":<bool>,"user":<pubUser>}`，同时 `Set-Cookie: session=<token>`。
副作用：`loginSucceeded(username)` 清零失败计数；`store.updateUser(u.id, { last_login_at: <zh-CN 本地时间> })`（try/catch 包裹，失败忽略）；`auth.log(username,'login',username,'')`。

**失败分支（按顺序）**：

| 情形 | 状态 | 精确 body | 其它 |
|---|---|---|---|
| `username` 或 `password` 为空 | **400** | `{"error":"请输入账号和密码"}` | — |
| `loginGate(username)` 拒绝（退避/锁定期） | **429** | `{"error":<gate 消息>}` | `Retry-After: <blocked.retryAfter \|\| 60>` |
| 账号不存在 **或** 密码不匹配，且此时**未**处于锁定 | **401** | `{"error":"账号或密码错误"}` | 无 Retry-After |
| 账号不存在 **或** 密码不匹配，且**刚刚触发锁定** | **429** | `{"error":"失败次数过多，该账号已被暂时锁定，请 10 分钟后再试"}` | `Retry-After: 600` |

**失败计数器（内存，重启即清空）**（374–420）：
- 常量：`LOGIN_FAIL_WINDOW = 10*60*1000`（统计窗口 10 分钟）、`LOGIN_LOCK_MS = 10*60*1000`（锁定 10 分钟）、`LOGIN_MAX_PER_ACCOUNT = 5`。
- 容器：`loginFails = new Map()`，key = `'u:' + username`（`failKey('u', username)`，账号名截断 64 字符），value = `{ n, first, until, last }`。
- `failState(key)`：存在且 `now - s.first > 10min` → 删除并新建 `{n:0, first:now, until:0, last:0}`。
- `trimFailTable()`：Map 超过 **5000** 条时按 `first` 升序丢掉最旧的一半。
- `loginGate(username)`（392–409）判定顺序：
  1. 无记录 → 放行（`null`）。
  2. `now - s.first > LOGIN_FAIL_WINDOW` → 删除记录，放行。
  3. `s.until && now < s.until` → 拒绝，`{ error: '失败次数过多，该账号已被暂时锁定，请稍后再试', retryAfter: ceil((s.until-now)/1000) }`。
  4. `s.n >= 5` → **设置** `s.until = now + 10min`，拒绝，`{ error: '失败次数过多，该账号已被暂时锁定，请 10 分钟后再试', retryAfter: 600 }`。
  5. **退避**：`wait = s.n * 500 - (now - s.last)`；`s.n > 0 && wait > 0` → 拒绝，`{ error: '尝试过于频繁，请 ' + (wait/1000).toFixed(1) + ' 秒后再试', retryAfter: ceil(wait/1000) }`（即连续失败 n 次后必须间隔 `n × 500ms`）。
  6. 否则放行。
- `loginFailed(username)`（410–417）：`s.n++`、`s.last = now`；`s.n >= 5` → `s.until = now + 10min`；返回当前是否处于锁定中。**成功登录立即清零**（`loginSucceeded` 删除 key）。
- **只按账号统计，不按 IP**（同学共享 NAT 出口）。**不做验证码**。
- 审计：仅当"已知账号 + 刚刚被锁定"时写 `auth.log(username,'login_locked',username,'失败次数过多，账号暂时锁定')`；未知账号不写日志（防刷日志）。

### 2.7 其他会话相关接口

- `POST /api/logout`（452–458）：销毁 `req.cookies.session` 对应会话 → `res.clearCookie('session')` → 若有用户写 `auth.log(u.username,'logout',u.username,'')` → `200 {"ok":true}`。**无鉴权要求**（门禁白名单内）。
- `GET /api/me`（468–482）：门禁白名单内。已登录时副作用：距上次 > 30 分钟则 `auth.log(u.username,'access','','访问网站')`；距上次 > 60 秒则 `store.updateUser(u.id,{lastSeenAt:<zh-CN>})`。**响应恒为 `200 {"user": <pubUser|null>}`**（未登录 `user:null`，**不是 401**）。
- `POST /api/complete-setup`（504–527）：body `{ position, position2, newPassword }`。见路由表。

---

## 3. 完整路由表（142 条注册）

**图例**：`—` = 无鉴权中间件（但仍受 §1.1 登录门禁约束，除非在白名单）；`requireUser` / `requireLevel(n)` / `requirePerm(perm,min)` / `requireElecAdmin(label)` 见表头。
所有错误响应均为 JSON `{"error":"<中文文案>"}`（另有 §1.1 的 `needLogin`、§3.5 的 `maintenance` 等附加键）。

### 3.1 认证与会话（auth & session）

| METHOD | Path | Auth | Request | Success (status + 精确 JSON 键) | Errors |
|---|---|---|---|---|---|
| POST | `/api/login` | —（白名单） | body `{username, password}` | 200 `{ok, firstLogin, user}` | 400 `请输入账号和密码`；429 + `Retry-After` `失败次数过多，该账号已被暂时锁定，请稍后再试` / `尝试过于频繁，请 N.N 秒后再试` / `失败次数过多，该账号已被暂时锁定，请 10 分钟后再试`；401 `账号或密码错误` |
| POST | `/api/logout` | —（白名单） | 无 | 200 `{ok}` | — |
| GET | `/api/me` | —（白名单） | 无 | 200 `{user}`（`user` 为 pubUser 或 `null`） | — |
| POST | `/api/complete-setup` | requireUser | body `{position, position2?, newPassword}` | 200 `{ok, user}`；重签 cookie | 400 `该账号已完成初始设置` / `新密码至少 6 位` / `密码过长` / `职位无效，请重新选择` / `两个职位不能选同一个` / `「X」已满（限额 N 人），请选择其他职位` |
| GET | `/api/positions` | requireUser | 无 | 200 `{positions:[{position, limit, used, available}]}`（`limit` 为 `null` 表示不限；非首次登录时 `positions:[]`） | 401 `未登录` |
| GET | `/api/meta` | —（白名单） | 无 | 200 `{version, subjects}`（`subjects` = 12 科数组） | — |
| POST | `/api/change-password` | requireUser | body `{oldPassword, newPassword}` | 200 `{ok}`；销毁旧会话并重签 cookie（**无 secure 属性**） | 401 `原密码错误`；400 `新密码至少 6 位` / `密码过长` |
| PUT | `/api/profile` | requireUser | body `{username}` | 200 `{ok, user}`；销毁旧会话并重签 cookie（**无 secure 属性**） | 400 `账号名不能为空` / `账号名需为 2~30 位小写字母/数字/下划线` / `新账号与当前相同`；409 `账号 X 已被占用` |

### 3.2 备忘录与作业（memos & homework）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/today` | — | 无 | 200 `{date, isToday}` | — |
| GET | `/api/memo` | — | query `date`（可选，缺省 = 生效日） | 200 `{date, isToday, isYesterday, memos, subjects, term, overrideActive, overrideDate, overrideFrom, overrideTo}`。`memos` = 学科→`{content,last_editor,last_edit_time,attachments}` 的对象（12 科全覆盖，空科为 `content:''`）；`term` = `memo.getTermInfo()`（未配置时 `{configured:false}`） | — |
| POST | `/api/memo` | requireLevel(1) | body `{date, subject, content}` | 200 `{ok}` | 400 `缺少日期或学科` / `日期格式错误` / `学科无效` |
| GET | `/api/memo-dates` | — | 无 | 200 `{dates:[...]}`（倒序） | — |
| GET | `/api/memo-history` | requireLevel(1) | query `{date, subject}` | 200 `{history:[{content, editor, time}]}`（最多 10 版，最新在前） | 400 `参数错误` |
| POST | `/api/memo-history/restore` | requireLevel(1) | body `{date, subject, index}` | 200 `{ok, content}` | 400 `参数错误` / `历史版本不存在` |
| GET | `/api/homework-done` | requireUser | query `date` | 200 `{date, subjects, long}`；`subjects` 只含该日期，`long` 是**该账号所有日期的长作业完成态并集**（跨天/跨设备一致） | 400 `日期格式应为 2026-09-25` |
| POST | `/api/homework-done` | requireUser | body `{date, subject?, done?, items?, longId?}` | 200 `{ok, date, subjects, long}`；写 `longId` 时完成态按账号唯一（取消会清掉所有日期的旧值） | 400 `日期格式应为 2026-09-25` / `没有要修改的内容` / `学科名过长` |
| GET | `/api/long-homeworks` | — | 无 | 200 `{longHomeworks:[{id,subject,content,due,createdBy,createdAt}]}`（`due >= today`，按 due 升序） | — |
| POST | `/api/long-homeworks` | requireLevel(1) | body `{subject, content, due}` | 200 `{ok, longHomework}` | 400 `学科无效` / `截止日期格式错误` / `作业内容不能为空` |
| PATCH | `/api/long-homeworks/:id` | requireLevel(1) | body 可含 `{subject?, content?, due?}` | 200 `{ok, longHomework}`；保留 id、创建信息和完成状态 | 400 `长作业 ID 无效` / `学科无效` / `截止日期格式错误` / `作业内容不能为空` / `没有要修改的内容`；404 `长作业不存在` |
| DELETE | `/api/long-homeworks/:id` | requireLevel(1) | path `id` | 200 `{ok}` | — |
| GET | `/api/stats` | — | query `days` | 200 `{range:{days, from, to}, stats:[{subject, days, items, chars, edits, lastEditor, lastTime}]}`（12 行，顺序 = SUBJECTS 顺序） | — |
| GET | `/api/greeting` | — | 无 | 200 `{text, date}`。`text` = 节日祝福文案或 `null`；`date` = `YYYY-MM-DD`（服务器本地日期）。判定顺序（867–899）：① `FESTIVAL_FIXED[mmdd]` 固定节日表；② `settings.holidays` 中当日 `type==='off'` 的条目，其 `name` 命中 `FESTIVAL_BY_HOLIDAY` 的关键词（按顺序取第一条）；③ 否则 `text:null` | — |

### 3.3 公告（announcements）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/announcements` | — | 无 | 200 `{announcements, today}`。每条 = 原记录 + `level`（非法值回落 `normal`）+ `active:true` + `seen:boolean`；按 `created_at` 倒序 | —（副作用：物理删除过期公告并删附件文件） |
| POST | `/api/announcements` | requireLevel(1) | body `{title, content, expiresAt?, level?}` | 200 `{ok, announcement}` | 400 `标题不能为空` / `过期日期格式错误` |
| DELETE | `/api/announcements/:id` | requireLevel(1) | path `id` | 200 `{ok}` | 404 `公告不存在` |
| POST | `/api/announcements/seen` | requireUser | body `{ids:[number]}` | 200 `{ok, seen:[id]}`（最多 200 条，只保留仍存在的公告 id） | — |
| POST | `/api/announcements/:id/attachments` | requireLevel(1) | multipart `file` | 200 `{ok, attachment:{id,file,kind,mime,name,size,by,at,expiresAt}}`（`expiresAt` 固定 `'never'`） | 404 `公告不存在`；400 `不支持的文件类型（图片 jpg/png/gif/webp ≤10MB，文档/压缩包 ≤100MB）`；413 `X不能超过 NM B`（`图片`/`文档`/`压缩包`） |
| GET | `/api/announcements/:id/attachments/:attId` | requireUser | path | **二进制流**：`Content-Type` = 附件 mime；`Cache-Control: private, max-age=86400`；`Content-Disposition: inline; filename="download<ext>"; filename*=UTF-8''<encoded name>`（非图片用 `attachment`） | 404 `附件不存在` / `文件已丢失` |
| DELETE | `/api/announcements/:id/attachments/:attId` | requireLevel(1) | path | 200 `{ok}`（附件不存在也返回 ok） | — |

### 3.4 倒计时与学期（countdown & term）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/countdown` | — | 无 | 200 `{enabled, items:[{label,date,daysLeft}], today}` | — |
| PUT | `/api/countdown` | requireLevel(1) | body `{enabled, items:[{label,date}]}` | 200 `{ok}` | 400 `倒计时最多 10 个` |
| GET | `/api/term` | — | 无 | 200 `{academicYear, termStart, termEnd}` | — |
| PUT | `/api/term` | requireLevel(2) | body `{academicYear, termStart, termEnd}` | 200 `{ok}` | 400 `开学日格式错误` / `学年最后一天格式错误` / `学年最后一天不能早于开学日` |

### 3.5 主页布局（home layout）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/home-layout` | requireUser | 无 | 200 `{blocks, canEdit, updatedAt, updatedBy}` | 401 `未登录` |
| PUT | `/api/home-layout` | requireElecAdmin(`主页布局`) | body `{blocks:[{id?,type,hidden?,key?,title?,text?,url?,desc?}]}` | 200 `{ok, blocks, updatedAt, updatedBy}` | 400 `参数不对` / `内容块最多 40 个` / `第 N 个内容块的类型不对` / `内置板块「X」不在允许列表里` / `内置板块「X」重复了` / `链接地址必须以 http:// 或 https:// 开头`；403 `权限不足：主页布局仅电教委员可访问` |

### 3.6 课程表（timetable）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/timetable` | — | 无 | 200 `{timetable, baseTimetable, swaps, appliedIds, skipped, termWeek, makeup, today, todaySchoolDay}` | — |
| PUT | `/api/timetable` | requireLevel(1) | body `{timetable: null \| {1..5: [[起,止,名称,类型],...]}}` | 200 `{ok, removedSwaps}` | 400 `课表格式错误` / `星期无效（仅 1~5）` / `周N 数据格式错误` / `周N 时段过多` / `时段格式错误` / `时间格式应为 HH:MM` / `开始时间需早于结束时间（X）` / `名称需为 1~30 字` / `类型无效` |
| POST | `/api/timetable/swaps` | requireLevel(2) | body `{a:{day,idx}, b:{day,idx}, mode:'perm'\|'temp', week?, note?}` | 200 `{ok, swap, swaps, conflict?}`（`conflict` 含 `{id,mode,week,warning}`） | 400 `换课的时段无效` / `请选择两个不同的时段` / `请选择有效的生效周次` / `请先保存课表后再设置换课` / `周N 的第 M 个时段不存在` / `这条换课已经存在`；403 `权限不足` |
| DELETE | `/api/timetable/swaps/:id` | requireLevel(2) | path `id` | 200 `{ok, swaps}` | — |

### 3.7 留言墙（wall）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/wall` | requireUser | 无 | 200 `{messages:[{id, content, anonymous, author, anonCode, mine, created_at, device, links, replyCount}]}`（按 id 倒序） | 401 `未登录` |
| GET | `/api/wall/:id` | requireUser | path `id` | 200 `{post, replies, replyCount}` | 404 `留言不存在` |
| POST | `/api/wall` | requireUser | body `{content, anonymous?, device?:{os,browser}}` | 200 `{ok}` | 400 `留言内容不能为空`；429 `发得太快了，请 30 秒后再试` |
| DELETE | `/api/wall/:id` | requireUser | path `id` | 200 `{ok}`（留言不存在也 ok） | 403 `只能删除自己的留言` |
| POST | `/api/wall/:id/replies` | requireUser | body `{content, anonymous?, device?}` | 200 `{ok, id, replyCount}` | 404 `留言不存在`；400 `回复内容不能为空`；429 `回得太快了，请 20 秒后再试` |
| DELETE | `/api/wall/:id/replies/:replyId` | requireUser | path | 200 `{ok}` | 403 `只能删除自己的回复` |

### 3.8 悄悄话 / 私信（messages & DM）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/messages/contacts` | requireUser | 无 | 200 `{users:[{id,name,nickname,position,blocked,blockedMe}], me:{id,name}}` | 401 `未登录` |
| GET | `/api/messages` | requireUser | 无 | 200 `{threads:[{thread,name,anonymous,mine,preview,unread,at,ts}], unread}` | 401 `未登录` |
| GET | `/api/messages/unread` | requireUser | 无 | 200 `{unread}` | 401 `未登录` |
| GET | `/api/messages/thread/:thread` | requireUser | path `thread` | 200 `{thread, anonymous, blocked, blockedMe, otherName, canReveal, messages:[{id,mine,text,at,read,imported,links}]}` | 404 `会话不存在` |
| POST | `/api/messages` | requireUser | body `{to, text, anonymous?}` | 200 `{ok, thread, delivered}`（`delivered` = 推送成功的连接数） | 400 `请选择收件人` / `内容不能为空` / `不能给自己发悄悄话`；404 `收件人不存在`；403 `你把对方拉黑了，先解除才能发` / `消息发送失败`；429 `发得太快了，缓一下` / `今天发的悄悄话太多了（上限 200 条）` |
| POST | `/api/messages/thread/:thread` | requireUser | path `thread`；body `{text}` | 200 `{ok, thread, delivered}` | 404 `会话不存在` / `对方账号已注销`；400 `内容不能为空`；403/429 同上 |
| POST | `/api/messages/thread/:thread/reveal` | requireUser | path `thread` | 200 `{ok, name}`（`name` = 真名 + `（匿名）`） | 403 `权限不足` / `只能查匿名发给你的会话`；404 `会话不存在` / `对方账号已注销`；400 `这不是匿名会话` |
| DELETE | `/api/messages/thread/:thread` | requireUser | path `thread` | 200 `{ok, removed, purged, purgedCount, remaining}` | 404 `会话不存在` |
| GET | `/api/messages/export` | requireUser | query `thread` | **文件下载**：`Content-Type: application/json; charset=utf-8`；`Content-Disposition: attachment; filename="chat-<safe>.json"`；体 = `{app:'班级在线平台', version:1, exportedAt, thread, withName, messages:[{mine,text,at}]}` | 404 `会话不存在` |
| POST | `/api/messages/import` | requireUser | body `{thread, data}`（`data` 为对象或 JSON 字符串） | 200 `{ok, added, skipped, total}` | 403 `只能导入你参与的会话`；404 `对方账号已注销`；400 `文件里没有可导入的消息` |
| POST | `/api/messages/:id/report` | requireUser | path `id`；body `{reason?}` | 200 `{ok}`（已举报时 `{ok:true, already:true}`） | 404 `消息不存在`；403 `只能举报你参与的会话`；400 `不能举报自己发的消息` |
| POST | `/api/messages/block` | requireUser | body `{userId? \| thread?, blocked}` | 200 `{ok, blocked:[userId]}` | 400 `参数不对` |
| DELETE | `/api/messages/:id` | requireElecAdmin(`悄悄话管理`) | path `id` | 200 `{ok}` | 404 `消息不存在`；403 `只能删除被举报过的消息`；403 `权限不足：悄悄话管理仅电教委员可访问` |
| GET | `/api/admin/dm-reports` | requireElecAdmin(`悄悄话管理`) | 无 | 200 `{reports:[{id,reason,reportedAt,reporter,fromName,toName,anonymous,text,context:[{id,text,at,by,mine,reportId}]}]}` | 403 `权限不足：悄悄话管理仅电教委员可访问` |
| POST | `/api/admin/dm-reports/:id/done` | requireElecAdmin(`悄悄话管理`) | path `id` | 200 `{ok}` | 404 `消息不存在`；403 同上 |

### 3.9 投票（votes）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/votes` | requireUser | 无 | 200 `{votes:[{id,title,options,counts,total,endsAt,anonymous,createdBy,created_at,voters,myChoice,closed}]}` | 401 `未登录` |
| POST | `/api/votes` | requireLevel(1) | body `{title, options[], endsAt?, anonymous?}` | 200 `{ok, vote}` | 400 `标题不能为空` / `至少需要 2 个选项` / `最多 20 个选项` |
| POST | `/api/votes/:id/ballot` | requireUser | path `id`；body `{choice}` | 200 `{ok}` | 404 `投票不存在`；400 `投票已结束` / `选项无效` |
| DELETE | `/api/votes/:id` | requireLevel(1) | path `id` | 200 `{ok}` | — |

### 3.10 班费与收支（funds & finance）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/finance` | — | 无 | 200 `{records:[...], summary:{income,expense,balance}}` | — |
| POST | `/api/finance` | requireLevel(2) | body `{date, type:'income'\|'expense', amount, desc?}` | 200 `{ok, record}` | 400 `日期格式错误` / `类型无效` / `金额需为正数` |
| DELETE | `/api/finance/:id` | requireLevel(2) | path `id` | 200 `{ok}` | 404 `记录不存在` |
| GET | `/api/funds` | — | 无 | 200 `{records, summary}` | — |
| POST | `/api/funds` | requireLevel(1) | body 同 finance | 200 `{ok, record}` | 400 同 finance |
| DELETE | `/api/funds/:id` | requireLevel(1) | path `id` | 200 `{ok}` | 404 `记录不存在` |
| POST | `/api/funds/:id/attachments` | requireLevel(1) | multipart `file` | 200 `{ok, attachment}`（`expiresAt:'never'`，仅图片） | 404 `记录不存在`；400 `不支持的文件类型` / `班费凭据仅支持图片（jpg/png/gif/webp）`；413 `图片不能超过 10MB` |
| GET | `/api/funds/:id/attachments/:attId` | requireUser | path | **二进制流**：`Content-Type` = `att.mime \|\| 'image/png'`；`Cache-Control: private, max-age=86400`；`Content-Disposition: inline; filename="img<ext>"; filename*=UTF-8''<name>` | 404 `图片不存在` / `文件已丢失` |
| DELETE | `/api/funds/:id/attachments/:attId` | requireLevel(1) | path | 200 `{ok}` | — |

### 3.11 值日（duty）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/duty` | — | 无 | 200 `{duty:{odd:{1..5:{jobs}}, even:{...}}, dutyJobs:[...], termWeek, todaySchoolDay}` | — |
| PUT | `/api/duty` | requirePerm(`duty`, 1) | body `{duty: null \| {odd, even}}` | 200 `{ok, duty}`（`duty:null` 时仅 `{ok}`） | 400 `格式错误`；403 `权限不足` |
| PUT | `/api/duty-jobs` | requirePerm(`duty`, 1) | body `{jobs:[string]}` | 200 `{ok, dutyJobs}` | 403 `权限不足` |

### 3.12 活动接龙（activities）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/activities` | requireUser | 无 | 200 `{myGender, activities:[{id,title,desc,place,date,time,deadline,capacity,gender,creatorName,canManage,closed,count,joined,myNote,people:[{name,note,at,me,userId?}],ts,created_at}]}` | 401 `未登录` |
| POST | `/api/activities` | requireUser | body `{title, desc?, place?, date?, time?, deadline?, capacity?, gender?}` | 200 `{ok, id}` | 400 `请填活动名称` / `你自己不符合这个性别限制` / `请先在「我的」里填一下性别，再发起限性别的活动` |
| POST | `/api/activities/:id/join` | requireUser | path `id`；body `{note?}` | 200 `{ok}`（已报名时 `{ok:true, already:true}`） | 404 `活动不存在`；400 `这个活动已经结束了` / `这个活动限性别，请先在「我的」里填一下性别` / `名额满了（N 人）`；403 `这个活动仅限男生` / `这个活动仅限女生` |
| POST | `/api/activities/:id/leave` | requireUser | path `id` | 200 `{ok}` | 404 `活动不存在` |
| POST | `/api/activities/:id/kick` | requireUser | path `id`；body `{userId}` | 200 `{ok}` | 404 `活动不存在`；403 `只有发起人或管理员能操作` |
| POST | `/api/activities/:id/close` | requireUser | path `id` | 200 `{ok, closed}` | 404 `活动不存在`；403 `只有发起人或管理员能操作` |
| DELETE | `/api/activities/:id` | requireUser | path `id` | 200 `{ok}` | 404 `活动不存在`；403 `只有发起人或管理员能删除` |

### 3.13 好友与用户（friends）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/friends` | requireUser | 无 | 200 `{friends:[{id,name,position,nickname,online,lastSeenAt,mutual,blockedMe}], requests:[]}`（`requests` 恒为空数组，保留给"好友申请"） | 401 `未登录` |
| POST | `/api/friends` | requireUser | body `{userId}` | 200 `{ok, friends:[userId], mutual}`（幂等） | 400 `参数不对` / `该账号还没完成首次设置`；404 `用户不存在` |
| DELETE | `/api/friends/:userId` | requireUser | path `userId` | 200 `{ok, friends:[userId]}`（幂等） | — |
| GET | `/api/users/search` | requireUser | query `q`（≤40 字符，lowercase） | 200 `{users:[{id,name,nickname,position,isFriend,isSelf}]}`（最多 20 条；`q` 空 → `{users:[]}`） | 401 `未登录` |
| GET | `/api/users/:id/profile` | requireUser | path `id` | 200 `{profile:{id,name,nickname,position,position2,signature,birthday,signatureHidden,birthdayHidden,hasBirthday,online,lastSeenAt,mutual,isFriend,self,since}}` | 404 `用户不存在`；403 `只有好友才能查看资料` / `无法查看该同学的资料` |

### 3.14 生日（birthday）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/birthday` | requireUser | 无 | 200 `{date, people:[{id,name,position,isSelf,isFriend}], wishes:[{id,userId,name,text,at,mine}], mine}` | 401 `未登录` |
| POST | `/api/birthday/wish` | requireUser | body `{text}`（≤60 字） | 200 `{ok, wish:{id,userId,name,text,at,mine}}` | 400 `今天没有人过生日` / `祝福不能为空` |
| DELETE | `/api/birthday/wish` | requireUser | 无 | 200 `{ok, removed}`（0/1） | — |
| PUT | `/api/me/birthday` | requireUser | body `{birthday:'MM-DD' \| ''}` | 200 `{ok, user}` | 400 `生日格式应为 月-日，比如 09-26` |

### 3.15 后台管理（admin）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/admin/users` | requireLevel(2) | 无 | 200 `{users:[...原始用户记录 + 可选 last_seen_at/last_seen_action], me}` | 403 `权限不足` |
| POST | `/api/admin/reset-user` | requireLevel(2) | body `{userId}` | 200 `{ok, newPassword, username, displayName}` | 400 `缺少 userId`；404 `用户不存在`；403 `权限不足` |
| POST | `/api/admin/create-user` | requireLevel(2) | body `{name, studentId}` | 200 `{ok, username, displayName, password}` | 400 `请输入姓名和学号` / `无法识别姓名拼音：X`；409 `账号已存在：X` |
| POST | `/api/admin/set-role` | requireLevel(2) | body `{userId, position, position2?}` | 200 `{ok, user}` | 404 `用户不存在`；400 `职位无效，请重新选择` / `两个职位不能选同一个` / `「X」已满（限额 N 人），请选择其他职位`；403 `不能修改同级超管账号的权限` |
| GET | `/api/admin/positions` | requireLevel(2) | 无 | 200 `{positions:[{position, limit, used, available}]}` | 403 `权限不足` |
| POST | `/api/admin/set-gender` | requireLevel(2) | body `{userId, gender:'male'\|'female'\|''}` | 200 `{ok}` | 400 `参数不对`；404 `用户不存在` |
| POST | `/api/admin/set-anon-code` | requireElecAdmin(`匿名代号`) | body `{userId, code?}` | 200 `{ok, code, history:[{code,until}]}` | 404 `用户不存在`；400 `代号格式应为「1 个字母 + 1 个数字」，如 K7` / `代号 X 已经被别人用了`；500 `代号已用尽，请手动指定一个` |
| GET | `/api/admin/logs` | requireLevel(1) + 电教委员 | query `limit`（默认 200，上限 1000） | 200 `{logs:[{id,actor,action,target,detail,created_at,actor_name}]}` | 403 `权限不足：仅电教委员可查看操作日志`；**503 `{"error":"日志功能维护中，请稍后再试","maintenance":true}`**（level≥2 但非电教委员） |
| GET | `/api/admin/raw-logs` | requireLevel(2) + 电教委员 | query `limit`（默认 1000，上限 5000） | 200 `{logs:[原始日志]}` | 403 `仅电教委员可查看原版日志` |
| GET | `/api/admin/ai-stats` | requireLevel(1) + 电教委员 | 无 | 200 `{stats: null}` 或 `{stats:{calls,inChars,outChars,total,tokCalls,inTok,outTok,mode,tokNote,updatedAt,byUser:[{id,name,calls,inChars,outChars,total,tokCalls,inTok,outTok,lastAt}]}}` | 403 `权限不足：AI 管理仅电教委员可访问` |
| DELETE | `/api/admin/users/:id` | requireLevel(2) | path `id` | 200 `{ok}` | 400 `不能删除自己的账号`；403 `不能删除同级超管账号`；404 `用户不存在` |

### 3.15.1 Dino 排行榜（dino）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/dino/leaderboard` | requireUser | 无 | 200 `{rows:[{rank,id,name,username,score,updatedAt}],myBest,myRank}`；按分数降序、更新时间升序、用户 id 升序 | 401 `未登录` |
| POST | `/api/dino/score` | requireUser | body `{score}`（0..1000000 整数） | 200 `{ok,best,rank,improved}`；每人只保留最佳成绩 | 400 `score 必须是 0 到 1000000 之间的整数`；401 `未登录` |

### 3.16 AI 助手 / AstrBot（AI & AstrBot）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/ai/status` | requireUser | 无 | 200 `{enabled, mode, name, models:[{id,label,sub,isDefault}]}` | 401 `未登录` |
| POST | `/api/ai/chat` | requireUser | body `{message, modelId?, messages?[]}` | **SSE 流**：`Content-Type: text/event-stream; charset=utf-8`、`Cache-Control: no-cache, no-transform`、`Connection: keep-alive`、`X-Accel-Buffering: no`；帧：`data: {"delta":"<文本>","mode":"delta"\|"replace"}\n\n`、`data: {"error":"..."}\n\n`、`data: {"resetSession":true,"error":"会话已失效，已自动重置，请再发一次"}\n\n`、`data: [DONE]\n\n`；注释帧 `: ok\n\n`（首帧）与 `: ping\n\n`（每 20s 心跳） | 403 `AI 助手未启用，请联系管理员在后台开启`；400 `AI 未配置…` / `消息不能为空`；429 `今日次数已用完（每天 N 次），明天再来吧` |
| GET | `/api/ai-chat` | requireElecAdmin(`AI 管理`) | 无 | 200 `{config:{…AI_DEFAULTS 全部字段, astrbotKey:'', hasAstrbotKey, models:[{id,label,model,baseUrl,provider,isDefault,hasKey}], defaultName}}` | 403 `权限不足：AI 管理仅电教委员可访问` |
| PUT | `/api/ai-chat` | requireElecAdmin(`AI 管理`) | body 全量或部分 | 200 `{ok}` | 403 同上 |
| POST | `/api/ai/test` | requireElecAdmin(`AI 管理`) | body `{card?}` 或 `{modelId?}` | 200 `{ok, reply}` | 400 `请先填写…`；502 `{error:<上游错误>}`；403 同上 |
| GET | `/api/ai/context-preview` | requireElecAdmin(`AI 管理`) | 无 | 200 `{context, length, errors:[], contextEnabled}` | 403 同上 |
| GET | `/api/admin/astrbot-sessions` | requireElecAdmin(`AI 管理`) | 无 | 200 `{total, ours, activeCount, stale:[id], list:[{id,title,updatedAt,active}]}` | 400 `AI 未配置 AstrBot 地址 / API Key`；502 `AstrBot 返回 N…` / `连不上 AstrBot：…` |
| POST | `/api/admin/astrbot-sessions/clean` | requireElecAdmin(`AI 管理`) | body `{ids:[string]}` | 200 `{ok, deleted}` | 400 `AI 未配置 AstrBot 地址 / API Key` / `没有可清理的会话（只会清理本站创建、且当前无人在用的会话）`；502 `AstrBot 返回 N：…` / `连不上 AstrBot：…` |

### 3.17 每日推送（push）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/push` | requireLevel(2) | 无 | 200 `{push:{enabled,url,time,format,method}}`（缺省 `{enabled:false,url:'',time:'08:00',format:'text',method:'POST'}`） | 403 `权限不足` |
| PUT | `/api/push` | requireLevel(2) | body `{push:{enabled,url,time,format,method}}` | 200 `{ok, push}` | 400 `启用推送需要填写 Webhook 地址`；403 `权限不足` |
| POST | `/api/push/test` | requireLevel(2) | 无 | 200 `{ok:true,status,body}` 或 `{ok:false,error}` | 403 `权限不足` |

### 3.18 备份（backups）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/backups` | requireLevel(2) | 无 | 200 `{backups:[{file,size,time}], dir}`（**v3.5.0 起**文件名匹配 `^classmemo-(\d{4}-\d{2}-\d{2}|manual-.+)\.sqlite3$`，按 mtime 倒序） | 403 `权限不足` |
| POST | `/api/backups/run` | requireLevel(2) | 无 | 200 `{ok, path}` | 403 `权限不足` |

### 3.19 系统日志（syslog）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/admin/syslog` | requireLevel(2) + 电教委员 | query `lines`（默认 300，上限 2000） | 200 `{path, custom, lines:[string]}` | 403 `仅电教委员可查看系统日志`；404 `未找到系统日志文件：请点「⚙ 日志路径」填入服务器上的日志绝对路径（如 /www/wwwlogs/xxx.log）` |
| PUT | `/api/admin/syslog` | requireLevel(2) + 电教委员 | body `{path}` | 200 `{ok, path}`（`path` 为空 → 清除并恢复自动探测） | 400 `路径需为服务器上的绝对路径（以 / 开头，如 /www/wwwlogs/xxx.log）`；403 `仅电教委员可配置日志路径` |

### 3.20 天气（weather）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/weather` | requireUser | query `refresh`（`'1'` 强制刷新） | 200 `{ok:true, city, lat, lon, updatedAt, current:{time,temp,feels,code,text,icon,humidity,windSpeed,windDir,precip}, today:{...}, days:[...], hourly:[...], cached, stale}`；功能关闭时 `{ok:false, error:'天气功能已关闭', city, lat, lon}`；失败时 `{ok:false, error:'天气获取失败：…', city, lat, lon}` | 401 `未登录`（**不返回非 200 的错误**，天气失败一律 200 + `ok:false`） |
| GET | `/api/weather/settings` | requireUser | 无 | 200 `{ok:true, settings:{city,lat,lon,enabled}}` | 401 `未登录` |
| PUT | `/api/weather/settings` | requireElecAdmin(`天气设置`) | body `{enabled?, city?, lat?, lon?}` | 200 `{ok:true, settings}` | 400 `城市名不能为空`；403 `权限不足：天气设置仅电教委员可访问` |

### 3.21 职位名额（positions）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/position-limits` | requireElecAdmin(`职位名额`) | 无 | 200 `{limits:{[职位]: number\|null}, used:{[职位]: number}, order:[...], configurable:[...]}` | 403 `权限不足：职位名额仅电教委员可访问` |
| PUT | `/api/position-limits` | requireElecAdmin(`职位名额`) | body `{limits:{[职位]: number}}`（补丁语义） | 200 `{ok, limits, used, order, configurable}` | 400 `参数不对` / `没有要保存的职位名额` / `职位「X」不存在` / `「X」本来就不限名额，不能设置` / `「X」的名额必须是 1~999 的整数` / `「X」现在已经有 N 个人了，名额不能设成 M`；403 同上 |

### 3.22 客户端下载（client download）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/client-download` | —（白名单） | 无 | 200 `{info:{version,date,installerUrl,installerSize,installerCode,portableUrl,portableSize,portableCode,notes,updatedAt,updatedBy}, canEdit:boolean}` | — |
| PUT | `/api/client-download` | requireElecAdmin(`客户端下载配置`) | body `{info:{…}}` 或直接 `{…}` | 200 `{ok, info}` | 400 `发布日期格式应为 2026-09-18 这样` / `安装版链接要以 http:// 或 https:// 开头` / `免安装版链接要以 http:// 或 https:// 开头`；403 `权限不足：客户端下载配置仅电教委员可访问` |
| GET | `/api/client-endpoint` | —（白名单） | 无 | 200 `{serverUrl, explicit, siteVersion, sessionDays}` | — |
| GET | `/downloads/latest.json` | — | 无 | 200 `{version, date, installer, portable, installerSize, portableSize, notes:[...]}`，`Cache-Control: no-cache` | — |

### 3.23 假期 / 调休（holidays）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/holidays` | — | 无 | 200 `{holidays:[{date,name,type:'off'\|'work',weekday?}]}` | — |
| PUT | `/api/holidays` | requireLevel(1) | body `{holidays:[{date,name,type,weekday?}]}` | 200 `{ok, holidays}`（按 date 升序） | 400 `格式错误` / `最多 500 条` / `日期格式错误：X` |
| GET | `/api/holidays/presets` | requireLevel(1) | 无 | 200 `{presets:[string]}` | 403 `权限不足` |
| POST | `/api/holidays/preset` | requireLevel(1) | body `{year}` | 200 `{ok, added, total}` | 400 `预设不存在`；403 `权限不足` |
| POST | `/api/holidays/sync` | requireLevel(1) | body `{year}` | 200 `{ok, synced, total}` | 400 `年份无效`（范围 2020–2100）；502 `同步失败：<原因>` / `同步失败：网络错误，请稍后再试` / `同步失败：连接超时`；403 `权限不足` |

### 3.24 覆盖显示（override）— 归入"备忘录与作业"语义

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| GET | `/api/override` | requireLevel(1) | 无 | 200 `{active, from, to, days, overrideOn, overrideMemoDate, today}`（非激活时 `from/to/days/overrideOn/overrideMemoDate` 全为空） | 403 `权限不足` |
| PUT | `/api/override` | requireLevel(1) | body `{date, from?, to?, days?}` | 200 `{ok, active, from, to, days, overrideMemoDate, today}`；`date` 缺失 → `{ok:true, active:false}` | 400 `日期格式错误` / `结束日期不能早于开始日期` / `一次最多设置 60 天`；403 `权限不足` |

### 3.25 "我的"资料（misc / profile）

| METHOD | Path | Auth | Request | Success | Errors |
|---|---|---|---|---|---|
| PUT | `/api/me/gender` | requireUser | body `{gender:'male'\|'female'\|''}` | 200 `{ok, gender}` | 400 `参数不对` |
| PUT | `/api/me/signature` | requireUser | body `{signature?, showSignature?, showBirthday?}` | 200 `{ok, user}` | 400 `没有要修改的内容` |
| PUT | `/api/me/profile` | requireUser | body `{nickname?, nicknameWall?, nicknameDM?}` | 200 `{ok, user}` | 400 `昵称不能包含换行或制表符` / `没有要修改的内容` |
| GET | `/api/support` | — | 无 | 200 `{profile: null \| {name,role,tagline,contacts[],intro[],skills[],project}}` | — |
| PUT | `/api/support` | requireLevel(2) | body `{profile: null \| {...}}` | 200 `{ok}`（`profile:null` 恢复默认）或 `{ok, profile}` | 400 `数据格式错误` / `姓名不能为空`；403 `权限不足` |

---

## 4. WebSocket `/ws`

### 4.1 升级与鉴权

- **路径**：`/ws`（`new WebSocketServer({ server, path: '/ws' })`，4892）。测试端口同样挂 `/ws`（4975），**共享同一份连接池与在线计数**（`registerWs` 同一函数）。
- **协议**：无子协议、无鉴权 header。浏览器握手是同源请求，**自动带 Cookie**。
- **认人**（`registerWs`，4913–4939）：从 `req.headers.cookie` 里用 `cookieFromHeader(header,'session')` 抠出 `session`（正则 `(?:^|;\s*)session=([^;]*)`，值做 `decodeURIComponent`，失败取原值）→ `auth.getUserByToken(token)` → `ws.userId = u ? u.id : null`。
- **未登录连接**：`ws.userId = null`，**仍加入 `clients`**（能收到所有广播），只是不计入在线、也收不到定向私信。
- **在线计数**：`online = Map<userId, count>`（内存，不落库）。同一用户多连接用计数而非布尔。`isOnline(userId)` = count > 0。
- **断开收尾**（`gone`，4925–4936）：`clients.delete(ws)`；`error` 与 `close` **只执行一次**（`ws._counted` 标志），避免在线计数减穿；最后一条连接断开时 `store.updateUser(ws.userId,{lastSeenAt: <zh-CN>})`。
- **重连**：客户端 `public/js/common.js:378 connectSync()` 断线后 3 秒重连；**重连成功后由客户端主动补拉数据**（`onReconnect` 回调），服务端不做补推。

### 4.2 报文信封

**客户端 → 服务端**：**服务端不读取任何客户端消息**（`registerWs` 只注册 `close` / `error` 监听，**没有 `message` 监听**）。因此客户端发送的内容被完全忽略，没有"请求—应答"协议。客户端实现（`common.js:382`）只 `new WebSocket(...)`，不 `send()`。

**服务端 → 客户端**：**纯 JSON 文本帧**，无信封包装，直接是事件对象本身（`broadcast`/`sendTo` 内 `JSON.stringify(msg)`）。

### 4.3 广播事件一览（`type` 字段）

| `type` | 附加负载键 | 发出位置 |
|---|---|---|
| `home-layout` | — | 1014（`PUT /api/home-layout`） |
| `announcement` | — | 1072、1083、1108、1133（公告增删 + 附件增删） |
| `countdown` | — | 1167 |
| `timetable` | — | 1466、1481、1490、1529（换课增删、课表保存/恢复默认） |
| `finance` | — | 1603、1613 |
| `funds` | — | 1639、1649、1676、1696 |
| `longhw` | — | 1775、1784 |
| `memo-update` | `date`, `subject`, `by`（= `req.user.username`） | 1825、2096、2122、2252（备忘录保存、附件上传、旧版 base64 上传、历史回滚） |
| `positions` | — | 1953（职位名额保存） |
| `holidays` | — | 2279、2324、2355（假期保存、预设导入、法定同步） |
| `duty` | — | 2436 |
| `vote` | — | 2479、2493、2499 |
| `wall` | — | 2637、2649、2675、2689 |
| `activities` | — | 3359、3382、3392、3406、3416、3427 |
| `birthday` | — | 3506、3514 |
| `dm` | `thread`, `fromName`, `preview`（正文前 40 字）, `at` | 2946（`sendTo(to.id, …)`，**仅发给收件人**，不广播） |

**广播语义**：`broadcast(msg)`（4942–4945）遍历 `clients` 全部 `send`，`try/catch` 吞掉异常（**不做失败连接清理**）。`sendTo(userId, msg)`（4948–4956）只发给 `ws.userId === userId` 的连接，返回送达条数 `n`（`delivered` 字段）。

**`dm` 事件的 `fromName` 规则**：`anonymous ? '匿名同学' : displayNameAt(me,'dm')`（匿名会话对收件人只显示"匿名同学"，不套昵称）。

---

## 5. 响应约定（Response conventions）

### 5.1 成功响应形状

| 家族 | 形状 | 例外 |
|---|---|---|
| 写操作（POST/PUT/PATCH/DELETE） | **绝大多数**为 `{"ok": true, ...}`，并按需附带实体：`{ok, user}`、`{ok, announcement}`、`{ok, vote}`、`{ok, record}`、`{ok, attachment}`、`{ok, blocks, updatedAt, updatedBy}`、`{ok, limits, used, order, configurable}`、`{ok, holiday}`… | `/api/memo` POST 只回 `{ok:true}`；`/api/attachments` POST 回 `{ok, attachment}`；`/api/timetable` PUT 回 `{ok, removedSwaps}`（**不是**纯 `{ok}`） |
| 读操作（GET） | **裸对象**（无 `ok` 包装）：`{version, subjects}`、`{date, isToday}`、`{date, subjects, long}`、`{blocks, canEdit, updatedAt, updatedBy}`、`{announcements, today}`、`{votes:[...]}`、`{users:[...]}`、`{threads:[...], unread}`… | 仅 `/api/weather*` 与 `/api/position-limits` 用 `{ok:true, ...}` |
| 半成功/带状态 | `/api/weather` 用 `ok:false` + `error` 表达业务失败（HTTP 仍是 200）；`/api/ai/status` 无 `ok` | — |

### 5.2 错误形状

- **统一**：`{"error": "<中文文案>"}`，`Content-Type: application/json; charset=utf-8`。
- **特例 1**（登录门禁，169）：`{"error":"请先登录后再使用","needLogin":true}`。
- **特例 2**（日志维护中，1970）：`{"error":"日志功能维护中，请稍后再试","maintenance":true}`。
- **特例 3**（已举报，3130）：`{"ok":true,"already":true}`（非错误）。
- **特例 4**（AI SSE 帧内）：`data: {"error":"..."}` 或 `data: {"resetSession":true,"error":"..."}`。
- **特例 5**（HTML 500）：**2169 行之后**注册的路由抛错 → Express 内置 finalhandler → `text/html` 的 HTML 错误页（不是 JSON）。

### 5.3 状态码约定

| 码 | 语义 | 典型文案 |
|---|---|---|
| 200 | 成功（含"业务失败但 HTTP 成功"的天气） | — |
| 400 | 参数/业务校验失败 | `日期格式错误`、`内容不能为空`、`权限不足`… |
| 401 | 未登录 / 原密码错误 | `未登录`、`原密码错误`、`账号或密码错误` |
| 403 | 已登录但权限不足 | `权限不足`、`权限不足：X仅电教委员可访问`、`只能删除自己的留言` |
| 404 | 实体不存在 | `公告不存在`、`投票不存在`、`会话不存在` |
| 409 | 冲突 | `账号已存在：X`、`账号 X 已被占用` |
| 413 | 文件过大 | `图片不能超过 10MB`、`文件过大（图片 ≤10MB，文档/压缩包 ≤100MB）` |
| 429 | 频率限制 | `发得太快了，请 30 秒后再试`、`失败次数过多…`、`今日次数已用完（每天 N 次），明天再来吧` |
| 502 | 上游服务错误 | `同步失败：…`、`AstrBot 返回 N`、`连不上 AstrBot：…`、`{error:<上游错误>}` |
| 503 | 功能维护中 | `日志功能维护中，请稍后再试` |

### 5.4 非 JSON 响应

| 路由 | 类型 | 说明 |
|---|---|---|
| `GET /api/announcements/:id/attachments/:attId` | **文件流**（`res.sendFile`） | `Content-Type` = 附件 mime；`Cache-Control: private, max-age=86400`；`Content-Disposition: inline|attachment; filename="download<ext>"; filename*=UTF-8''<encoded>` |
| `GET /api/funds/:id/attachments/:attId` | **文件流** | `Content-Type` = `att.mime \|\| 'image/png'`；`Content-Disposition: inline; filename="img<ext>"; filename*=UTF-8''<encoded>` |
| `GET /api/attachments/:date/:subject/:id` | **文件流** | 同公告附件 |
| `GET /api/messages/export` | **文件下载**（JSON 文本） | `application/json; charset=utf-8` + `Content-Disposition: attachment; filename="chat-<safe>.json"` |
| `POST /api/ai/chat` | **SSE 流** | `text/event-stream; charset=utf-8` + `X-Accel-Buffering: no` |
| `GET /downloads/latest.json` | JSON，但**旧客户端契约**（键名与 `/api/client-download` 不同：`installer`/`portable` 而非 `installerUrl`/`portableUrl`） | — |
| 静态资源 | 由 `express.static` 服务 `public/` | HTML/JS/CSS/图片 |
| 2169 行后路由的未捕获异常 | **HTML 500** | 见 §1.3 |

---

## 6. 第三方依赖使用位置

`package.json` 依赖：`bcryptjs`、`cookie-parser`、`express`、`multer`、`pinyin-pro`、`pngjs`、`sanitize-html`、`ws`。

| 依赖 | require 位置 | 使用点 | 用途（精确） |
|---|---|---|---|
| **bcryptjs** | `auth.js:3` | `auth.js:16` `hashPwd(p) = bcrypt.hashSync(p, 10)`（cost **10**）；`auth.js:17` `verifyPwd(p,h) = !!h && bcrypt.compareSync(p,h)` | 密码散列。调用点：`server.js:433`（登录校验）、`server.js:518`（首次设置）、`server.js:1857`（重置账号）、`server.js:1877`（创建用户）、`server.js:4862`（改密码）。**Rust 需用 bcrypt（cost 10）保持散列兼容**，否则老用户无法登录。 |
| **sanitize-html** | `memo.js:3` | `memo.js:77–89` `sanitize(content)` | 富文本白名单消毒。**唯一调用点**：`memo.js:103`（`saveMemo` 内 `sanitize(content)`）；`server.js:1823`（`POST /api/memo`）、`server.js:2250`（历史回滚）经 `memo.saveMemo` 间接使用。配置见 §7.10。 |
| **multer** | `server.js:354` | 配置 `server.js:355–361`；使用 `upload.single('file')`：`server.js:1087`（公告附件）、`server.js:1653`（班费凭据）、`server.js:2100`（作业附件）；错误处理 `server.js:2161–2168`（`err instanceof multer.MulterError`） | 磁盘存储（`multer.diskStorage`），先写临时文件（`tmp-<base36时间><5位随机>`）到 `UPLOAD_DIR`，校验通过后 `fs.renameSync` 改成正式名（`<base36时间><5位随机><ext>`）。`limits: { fileSize: 100*1024*1024, files: 1 }`。 |
| **pinyin-pro** | `accounts.js:2`（`const { pinyin } = require('pinyin-pro')`） | `accounts.js:5` `pinyin(name, { pattern:'first', toneType:'none', type:'array' })` → 取每字**首字母**、去声调、小写，拼成账号前缀；`makeUsername(name, studentId)` = 前缀 + 学号（`accounts.js:9–13`）。无拼音时抛 `无法识别姓名拼音：X` | 账号生成。`server.js:1870`（`POST /api/admin/create-user`）调用 `accounts.makeUsername(name, studentId)`。 |
| **pngjs** | **无 require** | **全仓库无任何使用点**（仅 `package.json:21` 与 `package-lock.json` 声明 `^7.0.0`） | **死依赖**：Rust 重写**不需要**它。 |
| **ws** | `server.js:8`（`const { WebSocketServer } = require('ws')`） | `server.js:4892` `new WebSocketServer({ server, path:'/ws' })`；`server.js:4940` `wss.on('connection', registerWs)`；`server.js:4975–4976` 测试端口同款 | 实时广播与定向私信推送。 |
| **cookie-parser** | `server.js:7` | `server.js:35` `app.use(cookieParser())` | 填充 `req.cookies`，供 `currentUser(req)`（229）读 `req.cookies.session`、以及 §1.1 登录门禁使用。**未使用 signed cookie**（无 secret）——`config.SESSION_SECRET` 只用于 DM 会话 id 的 HMAC（2771）与 AstrBot 相关，**不用于 cookie 签名**。 |

> `config.SESSION_SECRET`（`config.js:6`，默认 `'cb2n-memo-dev-secret-please-change'`）用途：`threadIdOf` 的 `crypto.createHmac('sha256', SESSION_SECRET)`。**改动它会让所有历史悄悄话会话 id 失效**（会话找不到）。

---

## 7. 需要仔细移植的非平凡算法

### 7.1 `computeStatsRange`（1224–1240）— days 的三态

被 `GET /api/stats` 调用（1242），入参 `rawDays = parseInt(req.query.days, 10)`（**缺省 → NaN**）、`today = memo.ymd(new Date())`、`termStart = settings.termStart`。

```
if (rawDays === -1)  →  所有：from = earliestRecordedDate() || today
                       spanDays = max(1, round((todayMs - fromMs)/MS_DAY) + 1)
                       返回 { days:-1, from, to:today, spanDays }
if (rawDays === 0)   →  本学期全部：from = /^\d{4}-\d{2}-\d{2}$/.test(termStart) ? termStart
                       : inferStatsTermStart(today)
                       spanDays = max(1, round((todayMs - fromMs)/MS_DAY) + 1)
                       返回 { days:0, from, to:today, spanDays }
否则                   →  days = (!Number.isFinite(rawDays) || rawDays <= 0) ? 30 : min(rawDays, 3650)
                       from = memo.ymd(new Date(todayMs - (days-1)*MS_DAY))
                       返回 { days, from, to:today, spanDays:days }
```

精确规则：
- **三态判断用的是严格相等 `=== -1` / `=== 0`**，所以 `days=-1` 与 `days=0` 精确命中；其它负数（如 `-5`）落入第三分支 → 因为 `<= 0` → **回落 30 天**；`NaN`（未传）也 → **30 天**；上界 **3650 天**。
- `spanDays` 对 -1/0 分支是"含头含尾的自然日数"，对正数分支直接等于 `days`。
- `inferStatsTermStart(today)`（1201–1208）：月份 ≥8 → `${y}-09-01`；月份 ===1 → `${y-1}-09-01`；否则 → `${y}-02-01`。**不再回退成"最近 30 天"**。
- `earliestRecordedDate()`（1212–1222）：扫描 `store.allMemos()` 的 `m.date` 与 `store.allWall()` 的 `created_at` 前 10 位（`/`→`-`）；**注释说还看 votes/messages，实际代码只看 memo 与 wall**；排序取最早；空 → `null`。
- `MS_DAY = 86400000`（1139）。
- 统计口径（1250–1279）：每学科一行 `{subject, days, items, chars, edits, lastEditor, lastTime}`；`days` = 有内容的天数；`items` = `countItems(lines)`；`chars` = 去空白后字符数；`edits` = 审计日志中 `action==='edit_memo'` 且 `target` 形如 `日期/学科` 的条数（取 `store.recentLogs(5000)`）；`lastEditor/lastTime` = `last_edit_time` 最大的一条（用 `parseEditTime` 转时间戳比较，**不能字符串比较**）。
- `htmlToText`（1172–1178）→ `countItems`（1180–1188）：≥2 行 → 行数；单行 → 用正则 `/(?:^|[\s(（])(\d{1,2})[.、）)．](?!\d)/g` 提取序号，取**最大序号值**，无序号 → 1。

### 7.2 `splitNoonLessons`（1385–1406）+ `withDisplayNames`（1345–1359）+ `ttRules.deriveForDisplay`

**顺序（`GET /api/timetable`，1416）**：
```
swaps.resolveTimetable(base, swaps, termWeek)   // 先换课
  → withDisplayNames(...)                        // 再改显示名
  → splitNoonLessons(...)                        // 再拆中午
  → ttRules.deriveForDisplay(...)                // 最后套晚自习/周五规则
```
注释明确："顺序有讲究：换课先做完，晚间规则才裁剪"。

**`withDisplayNames`**：只改每行的**第 3 个字段（名称）**，时间与类型原样。
- `TT_PREFIX_RULES`（1329–1334）：
  1. `/^(早自习|午自习|晚自习)[：:](.+)$/` → `${m[2]}${m[1]}`（`早自习：数学` → `数学早自习`）
  2. `/^学习方法指导[：:](.+)$/` → `${m[1]}`（`学习方法指导：体育` → `体育`）
- 逐条匹配，命中第一条即返回；不修改 `baseTimetable`。

**`splitNoonLessons`**：常量 `NOON_LUNCH_END='11:50'`、`NOON_CLASS_END='12:30'`（1379–1380）；`hhmmToMin`（1381–1384）解析 `H:mm`/`HH:mm`。
- 对每一行：`isLesson = Array.isArray(row) && row.length >= 4 && row[3] === 'lesson'`。
- **判据是时间跨度，不是行位置**：`a <= lunchEnd && b >= classEnd`（即横跨 11:50–12:30）才拆。
- 拆分结果（顺序固定）：
  1. 若 `a < 11:50` → 追加 `[row[0], '11:50', '午餐 + 午休', 'noon']`
  2. 追加 `['11:50', '12:30', row[2], 'lesson']`
  3. 若 `b > 12:30` → 追加 `['12:30', row[1], '课间', 'break']`
- **不满足跨度条件时整行原样保留**（`list.push(row)`）。
- **只改展示副本**，绝不写回 `baseTimetable` 或 `settings.timetable`（否则换课坐标 `{day,idx}` 全错位）。

**`ttRules.deriveForDisplay`**（`public/js/timetable-rules.js:126`）：
- 周一~周四（day 1–4）：裁掉 17:00 之后的行（跨越 17:00 的**截到 17:00**），然后**固定追加** 4 段：
  `[17:00,18:30,'晚餐 + 休息','dinner']`、`[18:30,20:00,'晚自习','selfstudy']`、`[20:00,20:10,'课间休息','break']`、`[20:10,21:30,'晚自习','selfstudy']`
- 周五（day 5）：16:10 之后开始的行丢弃，跨越 16:10 的截到 16:10。
- 其他天（周末）：只做自习归类，不补晚间安排。
- **自习归类**（`normalizeSelfStudy`）：行名包含 `早自习`/`晚自习`/`自习` 任一关键词（`SELFSTUDY_NAMES`）→ 强制 `type='selfstudy'`（不足 4 元素补空串）。

### 7.3 换课应用（`swaps.js`）

**`applySwap(tt, sw)`**（`swaps.js:28–45`）：
- `A = tt[sw.a.day][sw.a.idx]`，`B = tt[sw.b.day][sw.b.idx]`；任一不存在 → **返回 false**（跳过）。
- **只交换索引 2 和 3**（`for (const i of [2,3])`）：即**课程名 + 类型**，**时间（索引 0、1）保持不变**。
- 交换类型是为了支持"把课换到中午"：中午行 `noon` 换出后变成 `lesson`，换下来的"午餐+午休"标成 `noon`。**可逆**。
- 返回 `true`。

**`resolveTimetable(baseTimetable, swaps, termWeek)`**（`swaps.js:49–70`）：
- `baseTimetable` 为空 → `{timetable:null, applied:[], skipped:[]}`。
- 否则 `JSON.parse(JSON.stringify(base))` 深拷贝后逐条应用。
- `mode === 'temp'`：`termWeek == null` → `skipped.push({swap, reason:'学期未设置，临时换课无法判定周次'})`；`Number(sw.week) !== Number(termWeek)` → `skipped.push({swap, reason:'仅在第 N 周生效'})`。
- 应用成功 → `applied.push(sw)`；时段不存在 → `skipped.push({swap, reason:'对应时段已不存在（课表可能被修改过）'})`。
- **生效规则**：`perm` 一直生效；`temp` 仅当 `termWeek === week` 时生效，跨周自动还原。

**`cleanSwapInput(raw, termWeekNow)`**（`swaps.js:73–91`）：
- `day` 必须 `1 ≤ day ≤ 5`（Number 化）；`idx` 必须整数且 `0 ≤ idx ≤ 79`。
- 两端都合法否则 `{error:'换课的时段无效'}`；`A.day===B.day && A.idx===B.idx` → `{error:'请选择两个不同的时段'}`。
- `mode`：`'temp'` 否则一律 `'perm'`。
- `temp` 时 `week` 必须整数 `1 ≤ week ≤ 60`，否则 `{error:'请选择有效的生效周次'}`。

**`POST /api/timetable/swaps` 的额外校验**（1431–1474）：
- 基于**原始课表** `base[day][idx]` 存在性检查，错误 `周${day} 的第 ${idx+1} 个时段不存在`。
- 去重：`mode` + `week` + （有向/无向）时段对完全相同 → `{error:'这条换课已经存在'}`。
- **冲突不阻止**：同一对时段已有其它换课时，响应带 `conflict:{id,mode,week,warning}`，warning 文案：`同一对时段已有一条换课（永久生效|仅第 N 周），两条同时生效会互相抵消、等于没换。若想把「仅生效一次」改成「永久」，请先删除那一条。`
- 新记录：`{id: Date.now(), a, b, mode, week, by: display_name, at: <zh-CN>, note: ≤60}`。

**`PUT /api/timetable` 保存课表后清理失效换课**（1515–1530）：过滤掉 `sw.a.day[sw.a.idx]` 或 `sw.b.day[sw.b.idx]` 在新表里不存在的换课，条数变化时写回并记日志；响应 `{ok, removedSwaps}`。

### 7.4 Open-Meteo 天气代理 + 内存缓存 + 回退（546–765）

**设置**（`settings.weather`）：`{city, lat, lon, enabled}`。默认 `WEATHER_DEFAULT = {city:'上海', lat:31.2205, lon:121.4245, enabled:true}`。
- `weatherSettings()`（586–596）：`city` = `String(s.city||'上海').trim().slice(0,20) || '上海'`；`lat` 必须在 `[-90,90]`、`lon` 在 `[-180,180]`，否则回落默认；`enabled = s.enabled !== false`（**默认开**）。

**外部调用**（`httpJson`，600–610）：`fetch(url, {signal: AbortController, headers:{'User-Agent':'ClassMemo/'+VERSION}})`，**超时 12000 ms**（注释：冷启动 DNS+TLS 需 4~5 秒，8 秒会被打断）；非 2xx → `throw new Error('HTTP '+status)`。

**接口**：
- 天气：`https://api.open-meteo.com/v1/forecast?latitude=..&longitude=..&current=temperature_2m,relative_humidity_2m,apparent_temperature,precipitation,weather_code,wind_speed_10m,wind_direction_10m&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max&timezone=Asia/Shanghai&forecast_days=7`
- 地理编码：`https://geocoding-api.open-meteo.com/v1/search?count=1&language=zh&format=json&name=<城市>`

**缓存**（`WEATHER_TTL = 10*60*1000`，`WEATHER_STALE_MAX = 6*60*60*1000`）：
- `weatherCache = { at, city, payload }`；`weatherInflight` 单飞。
- `loadWeather(s, force)`（702–716）：
  - `fresh = payload && now-at < TTL && cache.city === s.city` → 返回 `{...payload, cached:true, stale:false}`（**`force` 会绕过 fresh 判断**）。
  - 否则若 `weatherInflight` 存在 → 直接返回同一个 Promise（并发合并）。
  - 否则发起 `fetchWeather`，成功写缓存并返回 `{...payload, cached:false, stale:false}`；`finally` 清 `weatherInflight`。
- **回退**（`GET /api/weather` 的 catch，726–732）：若 `weatherCache.payload` 存在且 `now - cache.at < 6h` → 返回 `{ok:true, ...base, city: cache.city || base.city, ...c, cached:true, stale:true}`（**用旧数据，不报错**）；否则 `{ok:false, error:'天气获取失败：' + msg, ...base}`。
- 城市变更后（`PUT /api/weather/settings`，762）**立即清空缓存**（`weatherCache = {at:0, city:'', payload:null}`）。
- **城市名改错时的保护**（746–759）：若请求未带合法 `lat/lon`，服务端调 `geocodeCity(city)`；查不到（抛错）→ **只改名字、保留旧坐标**。

**数据整形**（`fetchWeather`，625–699）：
- 所有时间为**北京时间**（`timezone=Asia/Shanghai`），服务端与浏览器**都不做时区换算**。
- `r1` = 保留 1 位小数，`r0` = 取整。
- `wmoText` / `wmoIcon`：`WMO_TEXT`（554–561）与 `WMO_ICON`（562–568）两张映射表；未知码 → `未知` / `🌡️`。
- `windDirText(deg)`（572–576）：`WIND_DIRS = ['北','东北','东','东南','南','西南','西','西北']`，索引 `Math.round(((d%360)+360)%360/45)%8`；非有限 → `''`。
- `dayAt(i)`：`{date, min, max, code, text, icon, precipProb, sunrise, sunset}`；`sunrise/sunset` 取 `String(...).slice(11,16)`（`HH:MM`）。
- `days[].weekday`：第 0 天 = `今天`，第 1 天 = `明天`，其余按 `new Date(date+'T00:00:00+08:00').getDay()` 取 `WEEK = ['周日','周一','周二','周三','周四','周五','周六']`。
- `hourly`：**从当前整点起的 24 条**。起点 `start = times.findIndex(t => t.slice(0,13) >= cur.time.slice(0,13))`；找不到 → `0`。每条 `{time:'HH:MM', at, temp, code, text, icon, precipProb}`。
- `current`：`{time, temp, feels, code, text, icon, humidity, windSpeed, windDir, precip}`。

### 7.5 AstrBot / OpenAI 兼容 AI 代理（3645–4673）

**配置**（`settings.aiChat`，`AI_DEFAULTS` 3649–3661）：
```
enabled:false, mode:'astrbot', astrbotUrl:'', astrbotKey:'', systemPrompt:'',
dailyLimit:20, context:true, ctxDays:7, assistantName:'', models:[]
```
`ctxDays` **只允许预设档位** `[7,30,90,180,365]`（4477–4480）。

**模型卡片**（`sanitizeModels`，3670–3711）：
- 每张卡片 = `{id,label,model,baseUrl,apiKey,provider,isDefault}`；长度上限 label 20 / model 100 / baseUrl 300（去尾斜杠）/ apiKey 200 / provider 60 / id 40。
- `label` 与 `model` 全空 → 跳过；`label` 空用 `model` 顶，反之亦然。
- **id 必须稳定**：已有 id 沿用（否则电教委员改个名 Key 就丢）；id 空或重复 → 用 `label`，重复则 `label (2)`、`label (3)`…
- **最多 10 张**。
- **默认模型有且只有一个**：勾多个只认第一个，一个没勾就认第一张（3705–3709）。
- `publicModels`（3715–3719）给普通前端：只 `{id,label,sub(=model),isDefault}`，**不下发 baseUrl/apiKey**。
- `modelsForAdmin`（3721–3727）给后台表单：`{id,label,model,baseUrl,provider,isDefault,hasKey}`，**apiKey 只回"有没有填"**。
- `PUT /api/ai-chat`（4456–4499）合并规则：`apiKey` 传空 = 保留原值（按 id 匹配旧卡片）；其他字段**未传即保留**（不重置）。

**`pickModel(cfg, wantId)`**（3761–3764）：`wantId` 必须在配置的卡片列表里查得到 → 否则用 `isDefault` 那张 → 否则第一张 → 否则 `null`。**不接受前端直接传模型名**（否则能用班级 Key 跑任意模型）。

**`resolveProvider(cfg, card)`**（3768–3781）：
- astrbot 模式：需 `astrbotUrl && astrbotKey`，否则 `{ok:false, err:'AI 未配置（AstrBot 地址 / API Key）'}`。
- openai 模式：无卡片 → `{ok:false, err:'AI 未配置：请先在后台添加一个模型卡片'}`；缺字段 → `{ok:false, err:'模型「X」还没填：接口地址、API Key、模型 ID'}`。

**`aiCall`（4201–4334）**：
- **astrbot**：`POST {astrbotUrl 去尾斜杠}/api/v1/chat`，headers `Authorization: Bearer <astrbotKey>`、`Content-Type: application/json`；body：
  ```
  { message: finalMsg, username: 'memo_' + username, session_id: 'memoapp-' + sessionId(去非 \w- 字符, 截 64),
    enable_streaming: true,
    selected_model?: model.model, selected_provider?: model.provider }
  ```
  `finalMsg` = `envNote`（运行环境说明，明确"这是网页不是 QQ 群，请勿调用群聊类工具"）+ `\n\n【以下是本班网站的实时数据】\n<context>\n\n【同学提问】\n<message>`（`context` 为空时省略该段）。
- **openai**：`POST {card.baseUrl 去尾斜杠}/chat/completions`，body `{model, stream:true, stream_options:{include_usage:true}, messages:[...]}`；messages = 可选 `system`（用户 systemPrompt）+ 环境说明 system + `【本班网站的实时数据】` system + 最近 **10** 条历史（跳过与本轮提问重复的非 assistant 项）+ 本轮 user。
- HTTP 客户端：Node `https`/`http` 原生 `request`，**timeout 120000 ms**。
- **SSE 解析**：按 `\n` 切行，只处理 `data:` 前缀行；`data` 为空或 `[DONE]` 跳过；JSON 解析失败 → 当纯文本增量 `onDelta(data,'delta')`；成功 → `extractDelta(obj)`。
- **非流式响应**（`content-type` 不含 `text/event-stream`）：JSON → `extractDelta` 一次性；纯文本 → 整体作为 `mode:'replace'`。
- 上游 ≥400：读 body → 尝试解析 `error.message` + `error.code|type` → `onFail(msg + ' [code]', status)`。

**`extractDelta`（3828–3868）** — 双模式：
- AstrBot 形态：`type` 为 `session_id`/`end`/`agent_stats`/`message_saved` → 无正文；`typeof o.data === 'string'` 且 `type` 非 `'plain'`（image/file/record 附件段）→ 无正文；`chain_type` 为 `reasoning`/`tool_call`/`tool_call_result` → 无正文；否则 `mode = (o.streaming === false) ? 'replace' : 'delta'`。
- OpenAI 形态：`choices[0].delta.content|delta.text` → `'delta'`；`choices[0].message.content` → `'replace'`；`choices[0].text` → `'delta'`。
- 通用兜底：`o.text`/`o.content`/`o.delta` → `'delta'`；`o.message.content|text` → `'replace'`。
- **字符串入参** → `{text:o, mode:'delta'}`。

**`extractUsage`（3790–3814）** — 深度 ≤4、命中一层即止（防重复计数）：
- 输入键候选：`prompt_tokens` / `input_tokens` / `promptTokens` / `inputTokens` / `prompt_token_count`。
- 输出键候选：`completion_tokens` / `output_tokens` / `completionTokens` / `outputTokens` / `candidates_token_count`。
- 总量键：`total_tokens` / `totalTokens`（只有总量时 outTok = max(0, total - in)）。
- 找不到返回 `null`。

**日限流**（4546–4555）：持久化在 `settings.aiUsage = {day, used:{userId:count}}`，**跨天惰性重置**（`day !== today` 就重置）。`dailyLimit > 0` 且 `used[uid] >= dailyLimit` → `429 {"error":"今日次数已用完（每天 N 次），明天再来吧"}`；否则 `used[uid]++` 并落盘。

**`POST /api/ai/chat` 的流与重试**（4530–4673）：
- **校验必须在建流之前**：`enabled` → 403；`resolveProvider` → 400；`message` 空 → 400。**一旦 `writeHead(200)` 就无法再回 4xx**。
- SSE 头：`Content-Type: text/event-stream; charset=utf-8`、`Cache-Control: no-cache, no-transform`、`Connection: keep-alive`、`X-Accel-Buffering: no`。
- 首帧写 `: ok\n\n`；心跳每 **20 秒**写 `: ping\n\n`；结束时写 `data: [DONE]\n\n` 并 `res.end()`。
- **断开检测挂 `res.on('close')`（不是 `req`）** —— Node 16+ 的 `req 'close'` 在请求体读完时就触发，挂 req 会导致流刚建立就结束。断开时 `upstream.destroy()` 中断上游。
- **session id 固定为 `'u' + req.user.id`**（4592），**不用前端传的**：控制会话数量（AstrBot 不自动过期）且防越权读别人上下文。
- **空回答自动重试一次**：首轮 `answerText` 为空且未重试 → 记 `ai_retry` 日志 → 300 ms 后 `runOnce(true)`；再空 → 记 `ai_empty` 日志（附上游帧类型序列，前 12 帧）。
- **用量统计**（`addAiStats`，3877–3904）：口径是**次数 + 字数**（`inChars`/`outChars`），**不是 token**（AstrBot 的 agent 循环内部消耗看不见）。上游给了精确 token 才累加，并用 `tokCalls` 记录覆盖率。`byUser` 按 userId 聚合（`{name, calls, inChars, outChars, tokCalls?, inTok?, outTok?, lastAt}`）。
- **错误翻译**（`aiErrorText`，4145–4199 / `friendlyAiError`，4135–4143）：按"同学接下来该做什么"分类，13 类固定文案（余额不足 / 密钥无效 / 无权限 / 模型不存在 / 限速 / 上下文过长 / 内容审核 / 5xx / 超时 / DNS / 连接拒绝 / 连接中断 / TLS / 会话失效 / 兜底）。**只有电教委员**的响应才追加 `\n\n（只有你能看到）上游原文：<前 160 字符>`（防止上游把 Key 回显给全班）。
- **错误日志节流**：同一错误文本 10 分钟内只记一次（`aiErrLoggedAt` Map，超过 200 条清空）。
- **会话失效**判定：`/session|会话|conversation/i.test(err)` → 下发 `{"resetSession":true,"error":"会话已失效，已自动重置，请再发一次"}`。

**`buildClassContext`（3924–4102）** — 班级实时上下文：
- `ctxDays` = `max(1, min(400, Number(cfg.ctxDays) || 7))`。
- **两个日期必须分开**：`today` = 真实日历日期（AI 回答"今天几号"用）；`shownDate` = 备忘录页面当前展示日期（受"今日默认显示"覆盖与 8:00 切点影响）。`shownDate !== today` 时额外追加一段明确说明。
- `CTX_FULL_DAYS = 7`（近 7 天给全文，每科截断 150 字）、更早的压缩到 60 字。
- `CTX_MEMO_BUDGET = 30000`（作业部分字符上限）；**超预算时按"日期块"整块丢弃最旧的**（绝不切在中间），并在抬头注明"最早 N 段已省略"。总长度上限 `CTX_MEMO_BUDGET + 8000`。
- **"今日作业速答"**（3955–3986）：先看今天；今天没有 → 往前找 `days` 天内**最近一次有记录**的日子，输出"今天没有作业，上一次作业在 N 天前（昨天/前天/N天前）"，并**显式警告不要把那次当成今天**。
- 值日用 `schoolDayOf(today)`（调休补课日按"补的那天"算）；`dow` 为 1–5 才输出值日。
- 倒计时读 `settings.countdowns`（**对象** `{enabled, items}`，不是数组！读时兼容数组）。
- **异常不吞**：`catch` 里把消息写进 `ctxErrors` 并 `auth.log('system','ai_ctx_error','',msg)`，`lines` 已收集内容不丢。
- `buildClassContextDebug`（4105–4113）返回 `{context, length, errors, contextEnabled}`。

**AstrBot 会话清理**（4347–4437）：
- 只处理 `session_id` 以 `memoapp-` 开头的会话（`MEMOAPP_SID = /^memoapp-/`）；活跃会话 = `memoapp-u<userId>`（每个学生一个）；**只删不活跃的**。
- `GET /api/admin/astrbot-sessions`：dry-run，列 `total/ours/activeCount/stale/list`。
- `POST /api/admin/astrbot-sessions/clean`：请求里的 id **再校验一遍**（前缀 + 非活跃）；`POST {base}/api/v1/chat/sessions/batch-delete` body `{session_ids:[...]}`。
- `astrbotFetch` 超时 **15000 ms**。

### 7.6 每日推送（webhook，非 web-push）—— 4755–4797

> **重要澄清**：`package.json` **没有** `web-push`（VAPID）依赖；本项目的"推送"是**通用 Webhook**（企业微信 / 钉钉 / 飞书 / 自建机器人），走普通 HTTP POST。Rust 重写**不需要**引入 Web Push 库。

- 配置 `settings.push = {enabled, url, time, format:'text'|'markdown'|'feishu', method:'GET'|'POST'}`（4721–4734）。`url` ≤500 字符；`time` 必须 `^\d{1,2}:\d{2}$`，否则 `'08:00'`；`format` 非法 → `'text'`；`method` 非法 → `'POST'`。启用但无 url → `400 启用推送需要填写 Webhook 地址`。
- **请求体模板**（`pushText`，4692–4717）：
  - `feishu` → `{msg_type:'text', content:{content:text}}`
  - `markdown` → `{msgtype:'markdown', markdown:{content:text}}`
  - 其他（含 `text`）→ `{msgtype:'text', text:{content:text}}`
- `method === 'GET'` 时**不带 body**（`req2.end()`），否则 `req2.end(body)`；headers `Content-Type: application/json` + `Content-Length`；**timeout 10000 ms**；成功判定 `statusCode >= 200 && < 300`；返回 `{ok, status, body(前 200 字符)}`，失败 `{ok:false, error}`。
- **推送内容**（`buildDailyDigest`，4677–4691）：标题 `📚 我的班级 作业提醒（<date>）`，`<date>` = `memo.getEffectiveDate().date`（**可能是被覆盖的日期**）。每科一行 `【学科】<内容（HTML 转纯文本，按行 join '；'）>`；长作业追加 `— 长作业 —` 与 `📌 学科（截止 YYYY-MM-DD）：内容`。无内容时 `今日暂无作业记录`。
- **定时器**（4781–4797）：每 **60 秒**检查一次：
  - 跨天（`lastBackupDay !== day`）→ `runBackup()`；
  - 推送：当前 `HH:MM` **精确等于** `cfg.time` 且 `lastPushKey !== day+' '+hhmm` → 发一次（`lastPushKey` 防重复）。
  - **精确匹配 minute**，所以进程重启可能错过当分钟；Rust 实现应保留同样语义（或更稳健，但要记录差异）。
- 启动时立即 `runBackup()`（4798）。

### 7.7 备份运行器（4742–4776）

- `BACKUP_DIR = path.join(path.dirname(config.DB_PATH), 'backups')` —— **必须跟着 `DB_PATH` 走**（曾因写死源码目录导致隔离测试覆盖真实备份）。
- `runBackup()`（4749–4763）：
  1. 目录不存在则 `mkdirSync(recursive)`。
  2. 源文件 = `path.join(path.dirname(config.DB_PATH), 'store.json')`；不存在 → 返回 `null`。
  3. 目标名 = `store-YYYY-MM-DD.json`（本地日期），`fs.copyFileSync` 覆盖（**同一天多次备份会覆盖同一个文件**）。
  4. 保留最近 **3** 天：列出匹配 `^store-\d{4}-\d{2}-\d{2}\.json$` 的文件，按名升序，`while (files.length > 3) 删除最旧`。
  5. 任何异常 → 返回 `null`（不抛出）。
- `GET /api/backups`：目录不存在 → `{backups:[], dir}`；否则倒序列出 `{file, size, time: mtime.toLocaleString('zh-CN',{hour12:false})}`。
- `POST /api/backups/run`：返回 `{ok: !!p, path: p || ''}`。
- **备份只复制 `store.json`** —— 不含 `uploads/` 与 **私聊加密密钥文件**（`dm-enc.key`，见 `message-crypto.js:31`）。

### 7.8 审计日志裁剪与其它保留策略（`store.js`）

- **操作日志保留 7 天**（`LOG_KEEP_DAYS = 7`，`store.js:94`）：`pruneLogs()`（101–107）在 `addLog` **每次写入后**调用 + 启动时调用。判据 `parseLocalTime(l.created_at)`（正则 `^(\d{4})/(\d{1,2})/(\d{1,2})[ T](\d{1,2}):(\d{1,2}):(\d{1,2})$`，月日**不补零**）；**解析失败的条目保留**（避免误删）。
- **作业打勾保留 60 天**（`HW_KEEP_DAYS = 60`）：`pruneHwDone()`（150–158），日期只认 `YYYY-MM-DD`（`parseYmd`），解析失败保留。
- **生日祝福保留 60 天**（`BIRTHDAY_KEEP_DAYS = 60`）：`pruneBirthdayWishes()`（162–170），判据是**祝福自带的 `date`**（那场生日的日期），不是写入时间。
- **附件过期清理**（`server.js:2170–2223`）：
  - `attExpired(a, todayYmd)`：`expiresAt === 'never'` → 不过期；`expiresAt` 是 `YYYY-MM-DD` → `expiresAt < today` 即过期（**到期日当天仍可看，次日开始清理**）；无 `expiresAt` → 回退"上传时间 + 3 天"（`ATT_DEFAULT_DAYS = 3`，2067）。
  - `pruneAttachments()`：遍历 `store.allMemos()` 的 attachments，删过期文件（`fs.unlinkSync`）并 `store.setAttachments` 覆写；**顺带清理上传残留的 `tmp-` 临时文件（mtime 超 1 天）**。
  - 频率：**启动时跑一次 + 每小时一次**（`setInterval(pruneAttachments, 60*60*1000)`，2223）。
  - `migrateAttachments()`（2203–2218）：旧附件记录补 `kind`/`mime`/`expiresAt`（幂等），启动时调用。
- **启动迁移顺序**（`store.js:315–324`，顺序要紧）：`backfillLastLogin()` → `seedGender()` → `seedAnonCodes()` → `seedHomeLayout()` → `pruneLogs()` → `pruneHwDone()` → `pruneBirthdayWishes()` → `save()`。**先回填再清理**（否则 7 天前的登录记录已被删，那批用户永远补不上 `last_login_at`）。
- **匿名代号**（`store.js:126–148`）：字母表 `ABCDEFGHJKLMNPQRSTUVWXYZ`（24 个，去掉 I/O）、数字 `23456789`（8 个，去掉 0/1）→ **192 种组合**；`makeAnonCode` 最多试 500 次，仍冲突 → 返回 `''`（显示时退回"匿名同学"）。
- **性别播种**（`store.js:199–210`）：`班主任` → `male`；学号 1–18 → `female`；19–46 → `male`；**47 号及以上留空不猜**。只填空值。
- **主页布局播种**（`store.js:211–275`）：
  - `HOME_BUILTIN_KEYS = ['greeting','countdown','progress','weather','birthday','homework','duty','notices']`（**前三个是"小条"**）。
  - `HOME_KEYS_LEGACY = ['homework','duty','notices','countdown','progress','greeting']`（v2.28 前）。
  - `HOME_NEW_KEYS = ['birthday','weather']`（新增内置块）。
  - `seedHomeLayout()`：**空数组也算"配过"**（不能拿 `length` 判断）；已配过 → 只跑 `migrateHomeLayoutOrder` 与 `backfillHomeNewKeys`，**一个块都不动**（用户删掉的不能被加回来）。
  - `migrateHomeLayoutOrder`：仅当"块数相同 + 顺序与 key 完全一致 + 都是内置 + 都没隐藏 + id 还是 `b1~b6`"才整表换成新默认。
  - `backfillHomeNewKeys`：把缺失的新内置块插在 `progress` 之后（找不到则 `homework` 之前，再不行放最后），id = `new-<key>`。
- **外部改动检测与三方合并**（`store.js:326–469`）：写盘前比较 `mtimeMs + size`，发现被外部改过则做**三方合并**（base = 上次落盘原文 / ours = 内存 / theirs = 磁盘）：逐字段判断谁相对 base 改过就用谁的，**两边都改过以我们为准**；**`password_hash` 特殊** —— 按 `pwdAt` 时间戳谁更晚用谁的（无 `pwdAt` 的视为更旧）。数组按主键（`id:` 或 `token:`）对齐合并。落盘为**原子写**（写 `.tmp` 再 `rename`）。

### 7.9 假期 / 调休同步（2256–2366）

- `settings.holidays` 元素：`{date:'YYYY-MM-DD', name:≤30, type:'off'|'work', weekday?:1..5}`。
- `PUT /api/holidays`：数组上限 **500**；`type` 只有 `'work'` 保留，其它一律 `'off'`；`name` 空则按 type 填 `'调休上课'` 或 `'假期'`；`type==='work'` 时 `weekday` 只保留 1–5；**按 date 升序**写回。
- **预设**（`HOLIDAY_PRESETS`，2284–2293）：`2025-2026学年`（寒假 2026-01-17~2026-02-22、暑假 2026-07-01~2026-08-31）、`2026-2027学年`（寒假 2027-01-23~2027-02-21、暑假 2027-07-01~2027-08-31）。`expandRanges`（2295–2306）把区间**逐日展开**成 `{date,name,type:'off'}`，**上限 400 条保险丝**。`mergeHolidays`（2308–2312）按 date 覆盖合并，其余保留，按 date 升序。
- **法定同步**（`POST /api/holidays/sync`，2328–2366）：调用 **`https://timor.tech/api/holiday/year/<year>`**（GET，headers `User-Agent: class-memo-app`、`Accept: application/json`，**timeout 10000 ms**，用 Node 原生 `https`）。
  - `year` 必须 `2020 ≤ year ≤ 2100`。
  - 响应 `{code:0, holiday:{...}}`；`code !== 0` 或结构异常 → `502 同步失败：接口返回格式异常`。
  - 每条：`date` 取 `v.date`（不符合 `YYYY-MM-DD` 则用 `${year}-${MM-DD}` 的 key 形式）；`name` 空则按 `v.holiday ? '假期' : '调休上课'`；`type = v.holiday ? 'off' : 'work'`。
  - 网络错误 → `502 同步失败：网络错误，请稍后再试`；超时 → `502 同步失败：连接超时`。
  - `done` 标志保证**只响应一次**。
- **`schoolDayOf(dateStr)`（1292–1307）** — 调休补课日的**唯一判定来源**（课表、值日、AI 上下文、客户端都用它）：
  - `iso = getDay()===0 ? 7 : getDay()`（1=周一…7=周日）。
  - 找不到该日期的假期 → `{dow: iso<=5 ? iso : 0, kind:'normal'}`。
  - `type==='work'` → `{dow: (1<=weekday<=5) ? weekday : (iso<=5 ? iso : 1), kind:'makeup', name, weekday}`（**没填补周几时：工作日按本来星期，周末兜底到周一 1**）。
  - `type==='off'` → `{dow:0, kind:'off', name}`。
- `makeupMap()`（1309–1317）：`{ 'YYYY-MM-DD': 1..5 }`，只取 `type==='work'` 且 `weekday` 在 1–5。

### 7.10 上传大小 / MIME 规则（2030–2124）

**类型表 `ATT_TYPES`**（2033–2049），按**扩展名小写**匹配：

| kind | max | label | 扩展名 → MIME |
|---|---|---|---|
| `image` | **10 MB** | `图片` | `.jpg`/`.jpeg`→`image/jpeg`、`.png`→`image/png`、`.gif`→`image/gif`、`.webp`→`image/webp` |
| `doc` | **100 MB** | `文档` | `.pdf`→`application/pdf`、`.doc`→`application/msword`、`.docx`→`…wordprocessingml.document`、`.xls`→`application/vnd.ms-excel`、`.xlsx`→`…spreadsheetml.sheet`、`.ppt`→`application/vnd.ms-powerpoint`、`.pptx`→`…presentationml.presentation`、`.txt`→`text/plain`、`.md`→`text/markdown` |
| `other` | **100 MB** | `压缩包` | `.zip`→`application/zip`、`.7z`→`application/x-7z-compressed`、`.rar`→`application/x-rar-compressed` |

- `attKindOf(filename)`（2050–2056）：按 `Object.entries(ATT_TYPES)` 顺序（image → doc → other）匹配 `path.extname(...).toLowerCase()`；不匹配 → `null`。
- **multer 硬限制**：`limits: { fileSize: 100*1024*1024, files: 1 }` —— 图片的 10 MB 限制是**应用层**检查，不是 multer 层。
- 尺寸错误文案：`${info.label}不能超过 ${Math.round(info.max/1024/1024)}MB` → `图片不能超过 10MB` / `文档不能超过 100MB` / `压缩包不能超过 100MB`，状态 **413**。
- **文件名编码修复**（`fixMultipartName`，2059–2062）：busboy 默认按 latin1 解码 multipart 文件名，浏览器发的 UTF-8 名会乱码 → `Buffer.from(name,'latin1').toString('utf8')`（对纯 ASCII 是恒等变换，可无条件套用）。
- **落盘命名**：`id = Date.now().toString(36) + Math.random().toString(36).slice(2,7)`；临时文件名 `tmp-<Date.now().toString(36)><5位随机>`；正式文件名 `<id><ext>`；校验通过后 `fs.renameSync(req.file.path, path.join(UPLOAD_DIR, file))`。
- **附件记录形状**：`{id, file, kind, mime, name(≤80), size, by(=display_name), at(=zh-CN), expiresAt}`。
  - 公告附件（1100）：`expiresAt: 'never'`（永久）。
  - 作业附件 / 旧版 base64（2118、2092）：`expiresAt = ymdOf(Date.now() + 3*86400000)`（上传日起 3 天）。
- **`UPLOAD_DIR` = `path.resolve(path.join(path.dirname(config.DB_PATH), 'uploads'))`（2032）**；`ensureUploadDir()` 惰性创建。
- **旧版 base64 兼容通道**（`legacyBase64Upload`，2071–2098，`POST /api/attachments` 在 `!req.file` 时走）：
  - body `{date, subject, name, dataUrl}`；`dataUrl` 必须匹配 `^data:(image\/[a-z+]+);base64,(.+)$`（不区分大小写）→ 否则 `400 仅支持图片文件`。
  - `IMG_MIME_TO_EXT = {'image/jpeg':'.jpg','image/png':'.png','image/gif':'.gif','image/webp':'.webp'}`；不在表内 → `400 仅支持 jpg / png / gif / webp`。
  - `buf.length > 10MB` → `413 图片不能超过 10MB`；base64 解码异常 → `400 文件内容无效`。
  - `name` 为空时默认 `图片<ext>`。
- **下载安全**（1115–1124、1682–1688、2138–2148）：`path.resolve(path.join(UPLOAD_DIR, att.file))` 后**必须 `p.startsWith(UPLOAD_DIR)`**，否则 `404 文件已丢失`（防目录穿越）；`fs.existsSync` 检查。
- **`Content-Disposition`**：图片 → `inline`，其它 → `attachment`；`filename="download<ext>"` + `filename*=UTF-8''<encodeURIComponent(name)>`（裸中文 setHeader 会抛错）。
- **班费凭据**：仅图片（`info.kind !== 'image'` → `400 班费凭据仅支持图片（jpg/png/gif/webp）`）。

### 7.11 `applySwap` 规则（见 §7.3）与富文本消毒配置（`memo.js:77–89`）

**`sanitize(content)`**：
```js
sanitizeHtml(content || '', {
  allowedTags: ['span', 'br', 'b', 'i', 'u', 'div'],
  allowedAttributes: { span: ['style'] },
  allowedStyles: {
    span: {
      'color':            [/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/, /^rgba?\([^;]*\)$/i],
      'background-color': [/^#([0-9a-fA-F]{3}|[0-9a-fA-F]{4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/, /^rgba?\([^;]*\)$/i],
    },
  },
  disallowedTagsMode: 'discard',
});
```
- **只允许 6 个标签**：`span`、`br`、`b`、`i`、`u`、`div`。其余标签（`p`/`a`/`script`/`img`…）**丢弃**（`disallowedTagsMode:'discard'`，**不是 escape**）。
- **只有 `span` 允许 `style` 属性**，且 `style` 里**只允许 `color` 与 `background-color` 两个属性**，取值必须是 `#RGB`/`#RGBA`/`#RRGGBB`/`#RRGGBBAA` 或 `rgb(...)`/`rgba(...)`（**任意内容但不得含 `;`**）。
- **白名单外的 style 属性会被剥掉**（sanitize-html 默认行为）。
- `memo.saveMemo`（102–114）在消毒后，若 `plainTextOf(clean)` 为空（只剩空格/换行/空标签）→ **归零为空串**（前端据此不显示勾选框）。
- `plainTextOf`（92–100）：`<br>`/`<div>` → `\n`，`</div>` → `''`，去全部标签，`&nbsp;` → 空格，再去所有空白（含全角空格 `　`）。
- **撤销编辑**：`saveMemo` 在内容变化时把旧版本压入历史（`store.pushHistory`，**最多 10 版，最新在前**）。

### 7.12 值日表归一化（2376–2413）

- `normalizeDutyCell(cell)`（2377–2391）：
  - `legacyPeople` = 旧格式字符串数组 → 用 `、` 连接；或对象格式取 `cell.people`。
  - `jobs` = `cell.jobs`（非数组则 `[]`）→ **最多 10 条**，每条 `{t: 名称≤12, w: 人员≤20}`，**过滤掉无名称的**。
  - 若 `jobs` 为空且有 `legacyPeople` → **按名字拆成多条**（分隔符 `[、,，;；\s]+`），每条任务名为 **`值日`**，最多 10 条（让每个人能单独改任务）。
  - 返回 `{jobs}`（**没有单独的 people 字段**）。
- `normalizeDuty(d)`（2392–2403）：输入非对象 → `null`；否则 `{odd: week(d.odd), even: week(d.even)}`，`week` 固定产出 **1..5** 五个键（缺失补 `{jobs:[]}`，同时兼容数字键与字符串键）。
- `migrateDuty()`（2405–2413）：**启动时**执行一次；若存在旧格式（单元格是数组）则写回归一化结果（幂等）。

### 7.13 其它需要照搬的细节

- **`parseLinks`（2723–2753）** — 消息/留言里的链接识别（**绝不对用户网址做 iframe**，只认平台 + 只取 ID）：
  - `LINK_KINDS`（2698–2717）：`netease`（网易云音乐，audio）、`qqmusic`（QQ音乐，audio）、`bilibili`（哔哩哔哩，video）；每个平台给出 `re` / `embed(id)` / `href(id)`。
  - 图片只认**以图片后缀结尾**的 URL（`IMG_IN_TEXT`：`png/jpe?g/gif/webp/bmp`，允许 `?query`）；其它一律当普通链接（防追踪像素）。
  - **最多 3 个**（`out.length < 3`）。
  - 去重：已识别成歌曲/视频/图片的 URL 不再额外挂一条 `link`；用**包含关系**判断（`u.includes(o.url) || o.url.includes(u)`），因为两边截取范围不同。
- **`threadIdOf(a, b, anonymous)`（2769–2774）**：`HMAC-SHA256(SESSION_SECRET, [a,b].sort().join('-') + '|' + (anonymous?'anon':'real')).hex.slice(0,16)` → **16 位十六进制会话 id**，不暴露对方 userId。
- **匿名按会话走**：`POST /api/messages/thread/:thread` 的匿名属性**取自会话首条**（`base[0].anonymous`），**不接受前端改写**（否则"先匿名再实名"会暴露历史）。
- **悄悄话限流**（`deliverMessage`，2918–2954）：同一会话内 **2 秒**内不能连发 → `429 发得太快了，缓一下`；**当天最多 200 条** → `429 今天发的悄悄话太多了（上限 200 条）`。**互相加了好友（mutual）完全免掉**（单向好友不豁免）。
- **删除语义**（`DELETE /api/messages/thread/:thread`，3095–3121）：默认只**对自己隐藏**（消息级 `deletedBy` 数组）；**双方都删过**的才物理删除（判据：`deletedBy` 同时包含 `from` 与 `to`）。响应 `{ok, removed, purged, purgedCount, remaining}`。
- **导入去重**（3032–3083）：去重键 = `JSON.stringify([text, created_at])`；上限 **2000 条**；正文截断 1000 字；`created_at` 用文件里的时间（解析不出来用现在），`ts` 同步还原（否则导入 2000 条会占满当天 200 条配额）；导入消息一律 `read_at = nowStamp()`（不产生未读红点）；标 `imported:true`。
- **`/api/messages/export` 文件名安全**（3020）：`('chat-'+thread).replace(/[^A-Za-z0-9._-]/g,'_').slice(0,40) || 'chat'` —— 防响应头注入。
- **留言墙频率限制**：主体 **30 秒**一条（2655–2663），回复 **20 秒**一条（2625–2627）；两者用 `parseEditTime` 解析 `created_at`。
- **匿名署名规则**（`wallAuthorOf`，2539–2545）：匿名时**不套昵称**（昵称稳定，套了就等于串线）；**只有电教委员**看到真名 + `（匿名）`；其他人看到 `匿名同学 <code>`。**设备信息只给本人**（`wallDeviceOf`，2549–2551：匿名且非本人 → `null`）。
- **`displayNameAt(user, where)`（2514–2519）**：`where='wall'` 看 `nicknameWall`、`where='dm'` 看 `nicknameDM`；开关开了且有昵称 → 用昵称，否则 `display_name || username`。
- **私聊加密**（`message-crypto.js`）：AES-256-GCM，envelope `{v:1, kid, iv, ct, tag}`（base64）；AAD = `mc.aad('dm', id, from, to, thread, field)`（`store.js:474–479`）；字段 `text`/`links`/`reportReason` 落盘为 `enc`/`encLinks`/`encReport`；**解密失败一律抛错，不退回明文**。密钥来自 `DM_ENC_KEY`（64 位十六进制）或 `DM_ENC_KEY_FILE`，都没有则用/生成默认文件 `<DB_PATH 目录>/dm-enc.key`（mode 0600），**不在 store.json、不进备份**。

---

## 附：重写时的"易碎点"清单

1. **`SESSION_SECRET` 不得改动** —— 改了所有悄悄话会话 id 失效。
2. **bcrypt cost 10** —— 否则老账号全部无法登录。
3. **登录门禁白名单 6 条** —— 少了 `/api/client-download` 等会导致旧客户端无法自更新。
4. **`/downloads/latest.json` 必须先于静态资源** —— 否则旧客户端永远收不到更新。
5. **cookie `path:'/'`** —— 显式设置；`change-password`/`profile` 的 cookie **无 `secure`**（照抄或明确改进并记录）。
6. **错误中间件位置在文件中段** —— 2169 行后的路由抛错返回 HTML 而非 JSON。
7. **`settings.countdowns` 是对象不是数组**（`{enabled, items}`）—— AI 上下文里曾因此抛异常。
8. **`settings.timetable` 的行索引是换课坐标** —— 展示层拆段绝不写回。
9. **`store.json` 是"整库读进内存、整库写回"** —— Rust 版需保留原子写 + 外部改动三方合并（尤其 `password_hash` 按 `pwdAt` 取新）。
10. **`store.lock` 单实例锁** —— `MEMO_NO_LOCK=1` 可跳过；Rust 版需等效实现。
11. **时区** —— 全站用服务器本地时区；`nowStr()` 格式 `YYYY/M/D HH:mm:ss`（**不补零**）；审计日志解析正则与之强绑定。
12. **`DAILY_RESET_HOUR = 8`** —— 8 点前显示昨天；可被"今日默认显示"覆盖（`overrideFrom`/`overrideTo` 区间，≤60 天）。
13. **前端依赖的字段名** —— `pubUser` 的 17 个键、`memos` 的学科 map、`term` 的 `{configured,...}` 等是前端硬约定。
