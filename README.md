# 🎓 ClassMemo Next — 班级门户（重构版）

由旧版 [Memo_App_Web](https://github.com/CBs2N/Memo_App_Web) 完全重构的班级协作平台。后端由 Node.js 迁移到 **Rust (Axum)**，前端由原生 HTML/JS 迁移到 **Vue 3**，并新增 **Windows 桌面端（Tauri 2）** 与 **Android 客户端**。三端共享同一套账号与实时数据。

> 旧版源码归档：[Memo_App_Web](https://github.com/CBs2N/Memo_App_Web)

---

## ✨ 功能特性

### 网页端
- 📚 **12 学科作业卡**：富文本编辑、颜色/高亮/序号快捷插入、按日期归档、8:00 自动切换日。
- ✅ **完成进度**：个人勾选、今日进度条、长作业跨天展示、截止日次日自动消失。
- 📎 **附件**：多选上传、进度/取消/失败详情、超管删除与保留期调整。
- 🗓️ **课表**：今日/全周视图、可编辑、换课、学期设置。
- 🧑‍🤝‍🧑 **分级权限**：超管 / 管理员 / 普通用户，职位名额限制，细粒度接口门禁。
- 🔄 **实时同步**：WebSocket 广播作业、消息、公告变更。
- 💬 **私聊与留言墙**：消息会话、未读红点、匿名留言。
- 📢 **公告 / 倒计时 / 投票 / 活动 / 班费收支 / 天气**：完整班级事务模块。
- 🛠️ **后台管理**：用户管理、日志、学期与布局配置、下载配置。
- 🎨 **多主题**：玻璃 / 霜冻 / 扁平 / 纸张 / 夜间 / 极客等，含深色模式与响应式布局。
- 📱 **PWA**：手机添加到主屏幕。
- 🦖 **Dino 跑酷**：内置小游戏，全站排行榜、全屏与横屏支持、键盘/触屏操作。

### Windows 桌面端（Tauri 2）
- 启动直达平台，托盘常驻、全屏检测、开机自启。
- **课表悬浮窗**：详细/精简/极简三态、可拖动、透明度、置顶、全屏自动隐藏。
- **自动更新**：检测网页资源变化自动刷新；检测客户端新版本自动下载安装包，设置页一键安装。

### Android 客户端
- WebView 外壳，同域共用登录态。
- 站内附件下载、外部链接策略、文件选择。
- **自动更新**：定期检测新版本并下载 APK，通知栏提示安装。

---

## 🧰 技术栈

| 层 | 技术 |
|---|---|
| 后端 | Rust · Axum · serde · bcrypt · SQLite |
| Web | Vue 3 · Vite · Pinia · vue-router |
| 桌面 | Tauri 2 · Rust · WebView2 |
| Android | Kotlin · WebView · DownloadManager |
| 实时 | WebSocket |
| 存储 | SQLite，附件落盘 |

## 📁 目录结构

```
.
├── crates/
│   ├── memo-core/      # 数据模型、存储、权限、加密
│   ├── memo-server/    # HTTP API 与 WebSocket
│   └── memo-cli/       # 命令行工具
├── apps/
│   ├── web/            # Vue 3 前端（含 legacy 编译块与浮窗页）
│   ├── desktop/        # Tauri 2 桌面端（Rust + 设置页 UI）
│   ├── android/        # Kotlin Android 客户端
│   └── server/         # 旧 Node 服务兼容层（过渡用）
├── docs/               # API 契约、数据模型、前端清单
└── scripts/            # 构建与校验脚本
```

## 🚀 构建

需要 Rust 1.77+、Node.js 18+、pnpm。

```bash
# Web
pnpm install
pnpm build:web

# 后端
cargo build --release

# Windows: 先装 NSIS，再执行 apps/desktop/build-desktop.ps1
# Android: 先装 JDK 17 + Android SDK 35，再执行 scripts/build-android.ps1
```

构建脚本：[build-desktop.ps1](apps/desktop/build-desktop.ps1) · [build-android.ps1](scripts/build-android.ps1)

## ⚙️ 配置

所有敏感配置通过环境变量注入，仓库内**不含任何密钥或真实部署地址**。常用变量：

| 变量 | 说明 |
|---|---|
| `PORT` | 服务端口（默认 3000） |
| `DB_PATH` | SQLite 数据库路径 |
| `SESSION_SECRET` | 会话签名密钥 |
| `DM_ENC_KEY` | 私聊加密密钥 |
| `PUBLIC_DIR` | 静态资源目录 |

客户端默认服务地址请用 `example.com` 占位，部署时通过构建环境或设置页覆盖。

## 📄 许可

许可见 [LICENSE](LICENSE)。

## 🙏 致谢

Dino 小游戏像素素材来自 Chromium 开源项目，详见 [apps/web/public/licenses/chromium-dino.txt](apps/web/public/licenses/chromium-dino.txt)。
