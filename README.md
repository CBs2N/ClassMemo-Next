# ClassMemo · 班级门户

在线班级平台：**Web 端 + Windows 桌面端 + Android 端**三端同源，账号与数据实时同步。

<small>ClassMemo is an online class platform. The web app, the Windows desktop client and the Android app share one backend, so accounts and data stay in sync in real time.</small>

## 技术栈 · Tech stack

- 后端：Rust + axum + SQLite，分片事务存储，带乐观锁并发控制
- Web：Vue 3 + Vite 单页应用，Service Worker 离线缓存
- 桌面端：Tauri 2 + Rust，Windows 安装版与免安装版、课表悬浮窗、客户端自动更新
- Android：Kotlin WebView 壳，复用 Web 端产物，APK 下载后校验 SHA-256 才安装

<small>The backend is Rust with axum on SQLite, using chunked transactions and optimistic locking for concurrency.
The web client is a Vue 3 single-page app with a Service Worker for offline caching.
The desktop client is built with Tauri 2 and ships as a Windows installer and a portable build, with a floating timetable window and self-update.
The Android client is a Kotlin WebView shell that reuses the web bundle and only installs an APK whose SHA-256 matches.</small>

## 目录结构 · Project layout

| 路径 Path | 说明 Description |
| :--- | :--- |
| `crates/memo-core` | 领域模型、存储层、鉴权与加密、备份与维护任务<br><small>Domain model, storage layer, authentication and encryption, backup and maintenance jobs</small> |
| `crates/memo-server` | HTTP 与 WebSocket 接口、路由与中间件（权限、CSRF、CSP、限流）<br><small>HTTP and WebSocket endpoints, routing and middleware (permissions, CSRF, CSP, rate limiting)</small> |
| `crates/memo-cli` | 运维体检命令行<br><small>Command line tool for operational checks</small> |
| `apps/web` | Web 端源码；`src/legacy` 是入库的编译视图产物<br><small>Web sources; `src/legacy` holds the checked-in compiled view bundles</small> |
| `apps/desktop` | Tauri 桌面端，Rust 壳 + Vue 设置页 + NSIS 安装脚本<br><small>Tauri desktop client: Rust shell, Vue settings page and the NSIS installer script</small> |
| `apps/android` | Android 壳，更新链、URL 策略与签名校验<br><small>Android shell: update chain, URL policy and signature checks</small> |
| `scripts` | 版本同步、脱敏导出与各端构建脚本<br><small>Version sync, sanitized export and per-platform build scripts</small> |
| `docs` | 接口契约与设计文档<br><small>API contract and design documents</small> |

## 构建 · Build

```bash
# Web
pnpm install
pnpm build:web

# 桌面端（Windows，需要 MSVC 与 NSIS）
powershell -ExecutionPolicy Bypass -File apps/desktop/build-desktop.ps1

# Android（需要 JDK 与 Android SDK）
powershell -ExecutionPolicy Bypass -File scripts/build-android.ps1

# 后端
cargo build --release -p memo-server
```

<small>Each platform builds into its own `dist/` directory. The desktop build needs the MSVC toolchain and NSIS; the Android build needs a JDK and the Android SDK.</small>

## 质量门 · Quality gates

```bash
pnpm lint        # ESLint
pnpm typecheck   # tsc
pnpm test        # vitest
cargo test --workspace
```

<small>CI runs the web lint, typecheck and tests, the full Rust test suite and the Android unit tests.</small>

## 版本号 · Versioning

`version.json` 是**版本号的唯一真相源**，其余位置由脚本一次性同步：

```bash
node scripts/set-version.mjs 3.6.30 --increment-android
```

只校验、不写文件：

```bash
node scripts/set-version.mjs
```

<small>`version.json` is the single source of truth for the version number; the script syncs every other place that has to spell it out. Running it without a version only validates the current state.</small>

## 发布 · Releases

客户端产物随 GitHub Release 发布：

- `ClassMemo-Setup-<版本>.exe` —— Windows 安装版
- `ClassMemo-Desktop-<版本>-portable.zip` —— Windows 免安装版
- `ClassMemo-Android-<版本>.apk` —— Android 安装包

客户端自动更新以服务端清单里的**文件名 + SHA-256** 为唯一执行依据，校验不通过一律拒绝安装。

<small>The client artifacts ship with each GitHub Release. A self-update is only accepted when both the file name and the SHA-256 in the server manifest match, so a tampered download is refused.</small>

### 两个分发变体 · Two distribution variants

同一份代码可以编出两个客户端：

- **公开版**：不含任何预置的服务器地址，首次启动由用户填写，用于公开发布
- **站内版**：编译期预置服务器地址，老用户升级后无需重新填写，只在站内分发

<small>The same sources build two clients. The public build carries no preset server address and asks for it on first launch; the site build bakes the address in at compile time, so existing users do not have to type it again after upgrading. They are different binaries with different checksums, so the two channels never mix.</small>

## 许可证 · License

AGPL-3.0。
