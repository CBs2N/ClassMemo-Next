# 班级平台 Android 端

版本：**0.1**（独立于 Web/桌面端的版本号）

Android 端是现有 Vue 站点的**安全原生外壳**，不复制业务逻辑：

- 仅允许加载 `BuildConfig.APP_BASE_URL` 声明的站点（host + 端口精确匹配）
- 从 HTTPS 降级到 HTTP 一律拒绝
- 证书错误直接取消加载，不提供“继续访问”
- 外部链接交给系统浏览器/拨号器
- 原生处理返回键、文件选择、附件下载、下拉刷新、离线重试
- 不暴露 `@JavascriptInterface`，网页不能调用任意原生能力

## 目录

```
app/src/main/java/.../
  core/     地址白名单、配置、外链、文件选择
  web/      WebView 安全装配与导航策略
  download/ 下载文件名推导与 DownloadManager
  MainActivity.kt  仅负责界面状态与生命周期
```

## 构建

需要 JDK 17+、Android SDK 35、Build Tools 35.0.0。

Windows 仓库路径含中文时，直接运行 `gradlew.bat` 会让测试进程加载不到测试类。
统一使用仓库根的一键脚本（自动复制到 ASCII 临时目录再构建）：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-android.ps1
```

脚本依次执行单元测试、Lint、Release 打包，并生成：

- `apps/android/dist/ClassMemo-Android-<版本>.apk`
- `apps/web/public/downloads/android.json`（版本、大小、SHA-256、站内下载地址）

可用环境变量覆盖工具链位置：`CLASSMEMO_JDK`、`CLASSMEMO_ANDROID_SDK`、
`CLASSMEMO_GRADLE_HOME`、`CLASSMEMO_ANDROID_BUILD_DIR`。

## 签名

`keystore.properties` 与 `keystore/*.jks` 不提交到版本库：

```properties
storeFile=keystore/classmemo-release.jks
storePassword=...
keyAlias=classmemo
keyPassword=...
```

发布时必须保留同一个 keystore，否则后续版本无法覆盖安装。

## 安全边界

- `android:usesCleartextTraffic=false` + Network Security Config 双保险
- `allowBackup=false`，避免登录 Cookie 被系统备份带走
- WebView 禁用文件/内容访问、混合内容、多窗口与地理位置
- 下载只接受本站 URL，并使用服务端 Cookie
- Release 开启 R8 混淆与资源压缩
