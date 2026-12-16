# 班级平台 Android 端

版本与仓库根 `version.json` 保持一致；`versionCode` 只通过 `scripts/set-version.mjs --increment-android` 显式递增。

Android 端是现有 Vue 站点的**安全原生外壳**，不复制业务逻辑：

- 站点地址使用 SharedPreferences 运行时配置，只加载通过 host + 端口精确匹配校验的地址
- 从 HTTPS 降级到 HTTP 一律拒绝
- 证书错误直接取消加载，不提供“继续访问”
- 外部链接交给系统浏览器/拨号器
- 原生处理返回键、文件选择、附件下载、下拉刷新、离线重试
- 仅暴露 `ClassMemoAndroidScroll.invalidate()` 这一个无参数、无返回值的 `@JavascriptInterface`，用于通知 DOM 滚动状态失效；不开放任意原生能力

## 目录

```
app/src/main/java/.../
  core/     地址白名单、运行时配置、外链、文件选择
  web/      WebView 安全装配、滚动桥与导航策略
  download/ 下载文件名推导与 DownloadManager
  MainActivity.kt  仅负责界面状态与生命周期
```

## 构建

需要 JDK 17+、Android SDK 35、Build Tools 35.0.0。

Windows 仓库路径含中文时，直接运行 `gradlew.bat` 会让测试进程加载不到测试类。
统一使用仓库根的一键脚本（自动复制到工作区内的镜像目录再构建）。工作区路径含非 ASCII 字符时，
脚本用临时 `subst` 盘符向 Gradle 提供 ASCII 镜像和缓存路径，结束后删除盘符映射：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/build-android.ps1
```

脚本先检查签名配置，依次执行单元测试、Lint、Release 打包和 APK 证书校验，然后：

- 输出 `apps/android/dist/ClassMemo-Android-<版本>.apk`
- 把同一个 APK 复制到 `apps/web/public/downloads/`
- 更新 `apps/web/public/downloads/android.json`（版本、大小、SHA-256、站内下载地址）
- 最后构建 Web，并清理 Android 构建镜像

可用环境变量覆盖工具链位置：`CLASSMEMO_JDK`、`CLASSMEMO_ANDROID_SDK`、
`CLASSMEMO_GRADLE_HOME`、`CLASSMEMO_ANDROID_BUILD_DIR`。
未设置时依次使用 `JAVA_HOME` / `ANDROID_HOME` 或工作区 `tools/android/`，缓存和镜像放在工作区 `build/android/`。

## 签名

`keystore.properties` 与 `keystore/*.jks` 不提交到版本库，也不会复制进构建镜像：

```properties
storeFile=keystore/classmemo-release.jks
storePassword=...
keyAlias=classmemo
keyPassword=...
```

脚本只把签名值通过进程环境传给 Gradle，并使用原始 keystore 完成签名；不会生成包含凭据的镜像配置。
发布时必须保留同一个 keystore，否则后续版本无法覆盖安装。

## 安全边界

- `android:usesCleartextTraffic=false` + Network Security Config 双保险
- `allowBackup=false`，避免登录 Cookie 被系统备份带走
- WebView 禁用文件/内容访问、混合内容、多窗口与地理位置
- 下载只接受本站 URL，并使用服务端 Cookie
- Release 开启 R8 混淆与资源压缩
