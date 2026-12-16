package com.cbs2n.classmemo.android.update

import android.app.DownloadManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.SharedPreferences
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.cbs2n.classmemo.android.R
import com.cbs2n.classmemo.android.core.AppConfig
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.concurrent.Executors

/**
 * 客户端自动更新：读取 /downloads/android.json，下载 APK 并在 SHA-256 校验通过后拉起安装器。
 *
 * 下载 ID、版本、URL 和预期哈希全部持久化；应用重启后仍以最新清单为准恢复或清理记录。
 *
 * 判定规则（状态机、SHA-256、文件删除归属）全部收敛在纯逻辑层 [UpdateDecision]，
 * 本类只负责取系统状态、读写文件和执行动作。
 */
class UpdateChecker(
    context: Context,
    config: AppConfig,
) {
    /**
     * 广播注册与安装器拉起一律使用 applicationContext。
     *
     * 用 Activity context 注册会一直持有 Activity（泄漏），
     * 并且可能在 Activity 已经销毁之后，仍从「死 Activity」拉起系统安装器。
     */
    private val appContext: Context = context.applicationContext

    @Volatile
    private var config: AppConfig = config

    // 仅由串行更新线程写入；广播与安装提示都必须对应已核对过清单的站点。
    private var verifiedConfig: AppConfig? = null

    private val executor = Executors.newSingleThreadExecutor()
    private val checkLock = Any()

    @Volatile
    private var receiver: BroadcastReceiver? = null

    @Volatile
    private var checkingFor: AppConfig? = null

    private val prefs: SharedPreferences
        get() = appContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    fun check(force: Boolean = false) {
        val now = System.currentTimeMillis()
        // 【P3-11】只有「未完成」的下载记录才豁免 30 分钟节流。
        // 旧实现只看「有没有记录」，而记录在下载成功之后仍然留着，
        // 于是每次 onResume（2.5 秒后触发）都会去拉一次 /downloads/android.json。
        // 现在按记录状态区分：还在下载（active）才豁免；已完成/已失败的按正常节流走。
        val hasActiveRecord = prefs.getString(KEY_DOWNLOAD_STATE, "") == STATE_ACTIVE
        val site = config
        val granted = prefs.getBoolean(KEY_WAITING_PERMISSION, false) &&
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && appContext.packageManager.canRequestPackageInstalls()
        if (!force && !hasActiveRecord && UpdateDecision.shouldThrottle(
                site.homeUrl, prefs.getString(KEY_LAST_SITE, null), granted,
                now - prefs.getLong(KEY_LAST_CHECK, 0L), INTERVAL_MS,
            )) return
        synchronized(checkLock) {
            if (checkingFor === site) return
            checkingFor = site
        }
        prefs.edit().putLong(KEY_LAST_CHECK, now).putString(KEY_LAST_SITE, site.homeUrl).apply()

        executor.execute {
            try {
                if (site !== config || executor.isShutdown) return@execute
                val manifest = fetchManifest(site) ?: return@execute
                if (site !== config || executor.isShutdown) return@execute
                prefs.edit().remove(KEY_WAITING_PERMISSION).apply()
                if (!UpdateDecision.newer(manifest.version, currentVersion())) {
                    cancelRecord()
                    return@execute
                }
                if (!UpdateDecision.isValidSha256(manifest.sha256)) {
                    cancelRecord()
                    toast("更新包缺少有效 SHA-256，已取消自动下载和安装")
                    return@execute
                }
                verifiedConfig = site
                resumeOrDownload(manifest)
            } catch (_: Exception) {
                // 离线或服务端不可达时保持现状；已有下载也只能在下一次拿到可信清单后安装。
            } finally {
                synchronized(checkLock) { if (checkingFor === site) checkingFor = null }
            }
        }
    }

    /** 服务器地址变更后切换到新站点。 */
    fun updateConfig(config: AppConfig) {
        if (this.config.homeUrl == config.homeUrl) return
        this.config = config
    }

    /**
     * 注销下载完成广播。Activity 销毁时必须调用。
     *
     * 广播是用 applicationContext 注册的，漏调也不会泄漏 Activity；
     * 这里再兜一层，避免注册对象长期挂在系统里。
     */
    @Synchronized
    fun release() {
        val r = receiver
        receiver = null
        if (r != null) {
            try {
                appContext.unregisterReceiver(r)
            } catch (_: Exception) {
                // 未注册或已被系统注销：忽略。
            }
        }
        // 收掉工作线程：Activity 销毁后这个检查器不会再被使用，
        // 留着线程只会白白占资源。shutdown() 不会打断已经排队的任务，
        // 下载完成的收尾动作仍然会跑完（记录已落盘，漏了也能靠下次 check 恢复）。
        executor.shutdown()
    }

    private fun fetchManifest(site: AppConfig): UpdateDecision.Manifest? {
        val endpoint = site.homeUrl.trimEnd('/') + "/downloads/android.json"
        val conn = URL(endpoint).openConnection() as HttpURLConnection
        return try {
            conn.connectTimeout = 5000
            conn.readTimeout = 8000
            conn.requestMethod = "GET"
            conn.instanceFollowRedirects = false
            if (conn.responseCode !in 200..299) return null
            val body = conn.inputStream.bufferedReader().use { it.readText() }
            val obj = JSONObject(body)
            val version = obj.optString("version", "").trim()
            val rawUrl = obj.optString("url", "").trim()
            val sha256 = obj.optString("sha256", "").trim().lowercase()
            if (!UpdateDecision.isSafeVersion(version) || rawUrl.isEmpty()) return null
            val absolute = resolveApkUrl(rawUrl, site) ?: return null
            UpdateDecision.Manifest(version, absolute, sha256)
        } finally {
            conn.disconnect()
        }
    }

    private fun currentVersion(): String = try {
        appContext.packageManager.getPackageInfo(appContext.packageName, 0).versionName.orEmpty()
    } catch (_: Exception) {
        ""
    }

    /** 只允许配置服务器同源的 http(s) 下载地址，拒绝 userinfo、fragment 和目录穿越。 */
    private fun resolveApkUrl(raw: String, site: AppConfig): String? {
        return try {
        if (raw.contains('\\') || raw.contains('%') || raw.contains("..") ||
            raw.contains("/./") || raw.endsWith("/.")
        ) return null
        val base = URI(site.homeUrl.trimEnd('/') + "/")
        val resolved = base.resolve(raw)
        val basePort = if (base.port >= 0) base.port else defaultPort(base.scheme)
        val resolvedPort = if (resolved.port >= 0) resolved.port else defaultPort(resolved.scheme)
        val valid = resolved.scheme in setOf("http", "https") &&
            resolved.scheme.equals(base.scheme, ignoreCase = true) &&
            resolved.host.equals(base.host, ignoreCase = true) &&
            resolvedPort == basePort && resolved.userInfo == null && resolved.fragment == null &&
            resolved.path.startsWith("/downloads/") && resolved.path.endsWith(".apk") &&
            !resolved.path.contains("//") && resolved.path.split('/').none { it == "." || it == ".." }
        if (valid) resolved.toString() else null
    } catch (_: Exception) {
        null
    }
    }

    private fun defaultPort(scheme: String?): Int = when (scheme) {
        "http" -> 80
        "https" -> 443
        else -> -1
    }

    private fun apkFile(version: String): File = File(
        Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
        "ClassMemo-Android-$version.apk",
    )

    /**
     * 读取下载记录。
     *
     * id <= 0 的「残缺记录」也要读出来：它代表「曾经入队过、但没记住 downloadId」，
     * 恢复时必须走 RECOVER_ORPHANED_DOWNLOAD，而不是当成「没有记录」。
     */
    private fun loadRecord(): UpdateDecision.Record? {
        val id = prefs.getLong(KEY_DOWNLOAD_ID, -1L)
        val version = prefs.getString(KEY_DOWNLOAD_VERSION, "").orEmpty()
        val url = prefs.getString(KEY_DOWNLOAD_URL, "").orEmpty()
        val sha256 = prefs.getString(KEY_DOWNLOAD_SHA256, "").orEmpty()
        if (id <= 0L && version.isEmpty() && url.isEmpty() && sha256.isEmpty()) return null
        if (!UpdateDecision.isSafeVersion(version) || url.isEmpty() || !UpdateDecision.isValidSha256(sha256)) {
            clearRecord()
            return null
        }
        return UpdateDecision.Record(id, version, url, sha256)
    }

    /**
     * 落盘「打算下载什么」——此时还没有 downloadId。
     *
     * 【P2-8】这一步必须发生在 enqueue 之前：
     * 旧实现是 enqueue 之后才写记录，进程正好死在两者之间时，
     * DownloadManager 还在下载但 App 里没有 downloadId，
     * 下次 check 会对同一条路径再入队一次 → 第二次必然 ERROR_FILE_ALREADY_EXISTS，
     * 失败分支又会把第一次已经下好的同名安装包删掉 → 更新包被删、反复重下。
     * 先落盘「意图」，即使进程被杀，下次也能找回那次下载而不是重复入队。
     */
    private fun saveIntent(manifest: UpdateDecision.Manifest): Boolean = prefs.edit()
        .putLong(KEY_DOWNLOAD_ID, -1L)
        .putString(KEY_DOWNLOAD_VERSION, manifest.version)
        .putString(KEY_DOWNLOAD_URL, manifest.url)
        .putString(KEY_DOWNLOAD_SHA256, manifest.sha256)
        .putString(KEY_DOWNLOAD_STATE, STATE_ACTIVE)
        .commit()

    /** 拿到 downloadId 后补写完整记录。 */
    private fun saveRecord(record: UpdateDecision.Record): Boolean = prefs.edit()
        .putLong(KEY_DOWNLOAD_ID, record.id)
        .putString(KEY_DOWNLOAD_VERSION, record.version)
        .putString(KEY_DOWNLOAD_URL, record.url)
        .putString(KEY_DOWNLOAD_SHA256, record.sha256)
        .putString(KEY_DOWNLOAD_STATE, STATE_ACTIVE)
        .remove(KEY_INSTALL_PROMPTED)
        .commit()

    private fun clearRecord() {
        prefs.edit()
            .remove(KEY_DOWNLOAD_ID)
            .remove(KEY_DOWNLOAD_VERSION)
            .remove(KEY_DOWNLOAD_URL)
            .remove(KEY_DOWNLOAD_SHA256)
            .remove(KEY_DOWNLOAD_STATE)
            .apply()
    }

    /** 下载已到终态（成功/失败），不再豁免 30 分钟节流。 */
    private fun markRecordCompleted() {
        prefs.edit().putString(KEY_DOWNLOAD_STATE, STATE_COMPLETED).apply()
    }

    /**
     * 取消当前下载：先从 DownloadManager 摘掉，再按不变式决定要不要删文件，最后清记录。
     */
    private fun cancelRecord() {
        val record = loadRecord()
        if (record != null) {
            val manager = downloadManager()
            if (record.hasDownloadId) {
                manager?.remove(record.id)
            }
            // 不变式：残缺记录（没有 downloadId）文件归属不明，绝不删。
            val other = manager?.let { hasOtherLiveDownload(it, record.version, record.id) } ?: false
            UpdateDecision.discardTargetFile(
                apkFile(record.version),
                record.hasDownloadId,
                null,
                other,
            )
        }
        clearRecord()
    }

    private fun downloadManager(): DownloadManager? =
        ContextCompat.getSystemService(appContext, DownloadManager::class.java)

    /**
     * 找出 DownloadManager 里所有写到同一条目标路径的其它下载任务，以及它们的状态。
     *
     * 删除安装包之前必须先问一遍：那条路径上的文件可能属于另一个 downloadId，
     * 删掉就等于毁掉别人已经下好的更新包。
     *
     * 已经 FAILED 的任务不会再写这个文件，既接管不了，也不算文件的所有者。
     */
    private fun downloadsOnSamePath(
        manager: DownloadManager,
        version: String,
        excludeId: Long,
    ): List<Pair<Long, Int>>? {
        val target = apkFile(version).absolutePath
        val found = mutableListOf<Pair<Long, Int>>()
        try {
            manager.query(DownloadManager.Query()).use { cursor ->
                val idIndex = cursor.getColumnIndex(DownloadManager.COLUMN_ID)
                val uriIndex = cursor.getColumnIndex(DownloadManager.COLUMN_LOCAL_URI)
                val statusIndex = cursor.getColumnIndex(DownloadManager.COLUMN_STATUS)
                if (idIndex < 0 || uriIndex < 0 || statusIndex < 0) return null
                while (cursor.moveToNext()) {
                    val id = cursor.getLong(idIndex)
                    if (id == excludeId) continue
                    val localUri = cursor.getString(uriIndex) ?: continue
                    val path = runCatching { Uri.parse(localUri).path }.getOrNull() ?: continue
                    if (path != target) continue
                    val status = cursor.getInt(statusIndex)
                    found.add(id to status)
                }
            }
        } catch (_: Exception) {
            return null
        }
        return found
    }

    /**
     * 接管同一路径的任务。只有确认可以重新入队时才返回 false。
     *
     * 只接管还活着的任务：接管一个已经 FAILED 的任务会形成
     * 「接管 → 发现它失败 → 再重下 → 再接管」的循环。
     */
    private fun adoptIfBusy(manager: DownloadManager, manifest: UpdateDecision.Manifest): Boolean {
        val tasks = downloadsOnSamePath(manager, manifest.version, -1L)
        if (tasks == null) {
            // 查询失败不代表目标空闲，不能继续删除文件或入队。
            toast("无法查询下载状态，请稍后重试")
            return true
        }
        // 文件已被删除时，历史成功记录不能阻止重新下载。
        val owner = UpdateDecision.targetOwner(tasks, apkFile(manifest.version).isFile) ?: return false
        val adopted = UpdateDecision.Record(owner, manifest.version, manifest.url, manifest.sha256)
        if (saveRecord(adopted)) {
            handleExisting(adopted, manifest, manager)
        } else {
            toast("无法保存下载记录，请稍后重试")
        }
        return true
    }

    /** 同一条目标路径上是否还有别的「活着的」下载任务（也就是文件可能属于别人）。 */
    private fun hasOtherLiveDownload(
        manager: DownloadManager,
        version: String,
        excludeId: Long,
    ): Boolean = downloadsOnSamePath(manager, version, excludeId)
        ?.any { (_, status) -> status != DownloadManager.STATUS_FAILED } ?: true

    private fun downloadStatus(manager: DownloadManager, id: Long): Int? = try {
        manager.query(DownloadManager.Query().setFilterById(id)).use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            val column = cursor.getColumnIndex(DownloadManager.COLUMN_STATUS)
            if (column < 0) null else cursor.getInt(column)
        }
    } catch (_: Exception) {
        UpdateDecision.STATUS_QUERY_FAILED
    }

    /** 失败原因（只有 FAILED 状态才有意义）。 */
    private fun downloadFailureReason(manager: DownloadManager, id: Long): Int? = try {
        manager.query(DownloadManager.Query().setFilterById(id)).use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            val column = cursor.getColumnIndex(DownloadManager.COLUMN_REASON)
            if (column < 0) null else cursor.getInt(column)
        }
    } catch (_: Exception) {
        null
    }

    /**
     * 依据最新清单推进下载：
     * 优先复用已有记录，其次找回被进程杀掉的残留下载，最后才全新下载。
     */
    private fun resumeOrDownload(manifest: UpdateDecision.Manifest) {
        val manager = downloadManager() ?: return
        val record = loadRecord()
        if (record == null) {
            startNewDownload(manifest)
            return
        }
        handleExisting(record, manifest, manager)
    }

    /** 残缺记录也必须先比对最新清单，不能直接安装旧版本。 */
    private fun handleExisting(
        record: UpdateDecision.Record,
        manifest: UpdateDecision.Manifest,
        manager: DownloadManager,
    ) {
        val status = if (record.hasDownloadId) downloadStatus(manager, record.id) else null
        val reason = if (status == DownloadManager.STATUS_FAILED) downloadFailureReason(manager, record.id) else null
        val shaOk = status == DownloadManager.STATUS_SUCCESSFUL &&
            UpdateDecision.sha256Matches(apkFile(record.version), record.sha256)
        when (UpdateDecision.decide(record, manifest, status, reason, shaOk)) {
            UpdateDecision.Action.INSTALL -> {
                markRecordCompleted()
                verifyAndInstall(record, true)
            }
            UpdateDecision.Action.WAIT_FOR_DOWNLOAD -> watchDownload()
            UpdateDecision.Action.RETRY_DOWNLOAD -> {
                discardOwnedFile(record, manager, reason)
                clearRecord()
                toast("客户端下载失败，请稍后重试")
            }
            UpdateDecision.Action.DISCARD_FILE_AND_RECORD -> {
                discardOwnedFile(record, manager, reason)
                clearRecord()
                toast("安装包 SHA-256 校验失败，已丢弃；请重新检查更新")
            }
            UpdateDecision.Action.ADOPT_EXISTING_DOWNLOAD -> adoptOrRetry(record, manifest, manager)
            UpdateDecision.Action.EXPIRE_RECORD -> {
                clearRecord()
                toast("下载记录已失效，请重新检查更新")
            }
            UpdateDecision.Action.DISCARD_RECORD_AND_RETRY -> {
                cancelRecord()
                startNewDownload(manifest)
            }
            UpdateDecision.Action.RECOVER_ORPHANED_DOWNLOAD -> handleResidual(record, manifest, manager)
            UpdateDecision.Action.KEEP_STATE -> Unit
            UpdateDecision.Action.START_DOWNLOAD -> startNewDownload(manifest)
        }
    }

    /**
     * 残缺记录：进程在 enqueue 与写入 downloadId 之间被杀。
     *
     * 这种情况下绝对不能对同一条路径重新 enqueue —— 那会让第二次下载必然
     * ERROR_FILE_ALREADY_EXISTS，失败分支又会把第一次已经下好的同名安装包删掉。
     * 正确做法：先看文件是否已经可用 → 再去 DownloadManager 找回那次下载 →
     * 两者都落空才清掉残留文件重新下载。
     */
    private fun handleResidual(
        record: UpdateDecision.Record,
        manifest: UpdateDecision.Manifest,
        manager: DownloadManager,
    ) {
        val target = apkFile(record.version)
        // (1) 目标文件可能已经下完并且校验通过 → 直接安装
        if (target.isFile && target.length() > 0L &&
            UpdateDecision.sha256Matches(target, record.sha256)
        ) {
            clearRecord()
            promptInstaller(target, record.version, record.sha256)
            return
        }
        // (2) 在 DownloadManager 里找回那次「已入队但没记住 id」的下载 → 补写 id
        if (adoptIfBusy(manager, manifest)) return
        // (3) 上面的查询已经证明没有别的任务在写这条路径 → 可以安全清掉残留文件重来
        if (target.exists() && !target.delete() && target.exists()) {
            toast("旧安装包无法替换，请清理下载目录后重试")
            return
        }
        clearRecord()
        startNewDownload(manifest)
    }

    /**
     * 下载因「目标文件已存在」失败：那条路径上多半还有另一个 downloadId。
     * 按不变式不能删那个文件，只能接管它；接管不到再回落到重新下载。
     */
    private fun adoptOrRetry(
        record: UpdateDecision.Record,
        manifest: UpdateDecision.Manifest,
        manager: DownloadManager,
    ) {
        if (adoptIfBusy(manager, manifest)) return
        val target = apkFile(record.version)
        if (target.isFile && target.length() > 0L &&
            UpdateDecision.sha256Matches(target, record.sha256)
        ) {
            clearRecord()
            promptInstaller(target, record.version, record.sha256)
            return
        }
        clearRecord()
        startNewDownload(manifest)
    }

    /** 全新下载：目标位置要么空着，要么是可直接使用的安装包，要么明确接管已有任务。 */
    private fun startNewDownload(manifest: UpdateDecision.Manifest) {
        val manager = downloadManager() ?: return
        val target = apkFile(manifest.version)
        if (target.isFile && target.length() > 0L) {
            if (UpdateDecision.sha256Matches(target, manifest.sha256)) {
                // 之前已经下好并且校验通过 → 直接安装
                promptInstaller(target, manifest.version, manifest.sha256)
                return
            }
        }
        // 排队中的任务可能尚未创建目标文件，或只创建了零字节文件。
        if (adoptIfBusy(manager, manifest)) return
        if (target.exists() && !target.delete() && target.exists()) {
            toast("旧安装包无法替换，请清理下载目录后重试")
            return
        }
        enqueue(manifest)
    }

    private fun enqueue(manifest: UpdateDecision.Manifest) {
        if (verifiedConfig !== config || executor.isShutdown) return
        val manager = downloadManager() ?: return
        val fileName = "ClassMemo-Android-${manifest.version}.apk"
        // 【P2-8】先把「意图」落盘，再入队（顺序不能颠倒）。
        val intentSaved = saveIntent(manifest)
        if (!intentSaved) {
            toast("无法保存下载记录，已取消自动更新")
            return
        }
        val id = try {
            val request = DownloadManager.Request(Uri.parse(manifest.url))
                .setTitle(fileName)
                .setDescription(appContext.getString(R.string.download_description))
                .setMimeType("application/vnd.android.package-archive")
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                .setAllowedOverMetered(true)
                .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, fileName)
            manager.enqueue(request)
        } catch (_: Exception) {
            clearRecord()
            toast("客户端下载失败，请稍后重试")
            return
        }
        val record = UpdateDecision.Record(id, manifest.version, manifest.url, manifest.sha256)
        if (!saveRecord(record)) {
            manager.remove(id)
            // 不变式：这里不删目标文件 —— 它可能属于另一个 downloadId。
            clearRecord()
            toast("无法保存下载记录，已取消自动更新")
            return
        }
        watchDownload()
        toast("正在下载客户端新版 ${manifest.version}")
        // enqueue 后立刻完成的下载可能早于广播注册，主动查一次状态补齐这个窗口。
        handleDownloadComplete(id)
    }

    @Synchronized
    private fun watchDownload() {
        if (executor.isShutdown || receiver != null) return
        val r = object : BroadcastReceiver() {
            override fun onReceive(ctx: Context, intent: Intent) {
                val id = intent.getLongExtra(DownloadManager.EXTRA_DOWNLOAD_ID, -1L)
                if (id <= 0L || id != prefs.getLong(KEY_DOWNLOAD_ID, -1L)) return
                synchronized(this@UpdateChecker) {
                    if (!executor.isShutdown) executor.execute { handleDownloadComplete(id) }
                }
            }
        }
        try {
            // 用 applicationContext 注册：用 Activity context 注册会一直持有 Activity。
            ContextCompat.registerReceiver(
                appContext,
                r,
                IntentFilter(DownloadManager.ACTION_DOWNLOAD_COMPLETE),
                ContextCompat.RECEIVER_NOT_EXPORTED,
            )
            receiver = r
        } catch (_: Exception) {
            // 广播注册失败不影响主动查询；下次 check 仍会恢复持久化记录。
        }
    }

    private fun handleDownloadComplete(id: Long) {
        if (verifiedConfig !== config || executor.isShutdown) return
        val manager = downloadManager() ?: return
        val record = loadRecord() ?: return
        if (record.id != id) return
        val status = downloadStatus(manager, record.id)
        val reason = downloadFailureReason(manager, record.id)
        val shaOk = status == DownloadManager.STATUS_SUCCESSFUL &&
            UpdateDecision.sha256Matches(apkFile(record.version), record.sha256)
        when (UpdateDecision.decideExisting(status, reason, shaOk)) {
            UpdateDecision.Action.INSTALL -> {
                markRecordCompleted()
                verifyAndInstall(record, true)
            }
            UpdateDecision.Action.DISCARD_FILE_AND_RECORD -> {
                discardOwnedFile(record, manager, reason)
                clearRecord()
                toast("安装包 SHA-256 校验失败，已丢弃；请重新检查更新")
            }
            UpdateDecision.Action.RETRY_DOWNLOAD -> {
                discardOwnedFile(record, manager, reason)
                clearRecord()
                toast("客户端下载失败，请稍后重试")
            }
            UpdateDecision.Action.ADOPT_EXISTING_DOWNLOAD ->
                adoptOrRetry(record, record.toManifest(), manager)
            UpdateDecision.Action.EXPIRE_RECORD -> {
                clearRecord()
                toast("下载记录已失效，请重新检查更新")
            }
            else -> Unit
        }
    }

    /**
     * 【P2-8 不变式】只删除「确定属于当前记录」的安装包。
     * 文件可能正被另一个 downloadId 使用，那样的文件一律不删。
     */
    private fun discardOwnedFile(
        record: UpdateDecision.Record,
        manager: DownloadManager,
        reason: Int?,
    ): Boolean {
        val other = hasOtherLiveDownload(manager, record.version, record.id)
        return UpdateDecision.discardTargetFile(
            apkFile(record.version),
            record.hasDownloadId,
            reason,
            other,
        )
    }

    /**
     * 校验并拉起安装器。
     *
     * @param shaOk 调用方是否已经完成 SHA-256 校验（避免重复读一遍几十兆的安装包）
     */
    private fun verifyAndInstall(record: UpdateDecision.Record, shaOk: Boolean): Boolean {
        val apk = apkFile(record.version)
        if (!apk.isFile || apk.length() <= 0L) {
            cancelRecord()
            toast("安装包不完整，已清理下载记录，请重新下载")
            return false
        }
        if (!shaOk) {
            cancelRecord()
            toast("安装包 SHA-256 校验失败，已丢弃；请重新检查更新")
            return false
        }
        promptInstaller(apk, record.version, record.sha256)
        return true
    }

    private fun promptInstaller(apk: File, version: String, sha256: String) {
        val site = verifiedConfig ?: return
        val promptKey = "$version:$sha256"
        post {
            if (site !== config || executor.isShutdown) return@post
            if (prefs.getString(KEY_INSTALL_PROMPTED, "") == promptKey ||
                prefs.getBoolean(KEY_WAITING_PERMISSION, false)) return@post
            if (launchInstaller(apk)) {
                prefs.edit().putString(KEY_INSTALL_PROMPTED, promptKey).apply()
            }
        }
    }

    /** 必须在主线程调用；只有真正打开安装器后才记录，避免权限设置页吞掉后续重试。 */
    private fun launchInstaller(apk: File): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
            !appContext.packageManager.canRequestPackageInstalls()
        ) {
            toastNow("请在系统设置里允许本应用安装未知应用")
            try {
                appContext.startActivity(
                    Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES)
                        .setData(Uri.parse("package:${appContext.packageName}"))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
                prefs.edit().putBoolean(KEY_WAITING_PERMISSION, true).apply()
            } catch (_: Exception) {
                toastNow("无法打开未知应用安装设置")
            }
            return false
        }
        val installUri = try {
            FileProvider.getUriForFile(appContext, "${appContext.packageName}.fileprovider", apk)
        } catch (_: Exception) {
            toastNow("安装包路径不可用，请重新下载")
            return false
        }
        val install = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(installUri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return try {
            appContext.startActivity(install)
            toastNow("正在启动安装程序…")
            true
        } catch (_: Exception) {
            toastNow("无法自动打开安装器，请到下载目录手动安装")
            false
        }
    }

    private fun toast(message: String) {
        post { toastNow(message) }
    }

    private fun toastNow(message: String) {
        Toast.makeText(appContext, message, Toast.LENGTH_LONG).show()
    }

    private fun post(block: () -> Unit) {
        android.os.Handler(android.os.Looper.getMainLooper()).post(block)
    }

    private companion object {
        private const val PREFS = "classmemo.update"
        private const val KEY_LAST_CHECK = "lastCheck"
        private const val KEY_LAST_SITE = "lastCheckSite"
        private const val KEY_WAITING_PERMISSION = "waitingInstallPermission"
        private const val KEY_DOWNLOAD_ID = "downloadId"
        private const val KEY_DOWNLOAD_VERSION = "downloadVersion"
        private const val KEY_DOWNLOAD_URL = "downloadUrl"
        private const val KEY_DOWNLOAD_SHA256 = "downloadSha256"
        private const val KEY_DOWNLOAD_STATE = "downloadState"
        private const val KEY_INSTALL_PROMPTED = "installPrompted"

        /** 下载进行中：豁免 30 分钟节流。 */
        private const val STATE_ACTIVE = "active"

        /** 下载已到终态：不再豁免节流。 */
        private const val STATE_COMPLETED = "completed"

        private const val INTERVAL_MS = 30 * 60 * 1000L
    }
}

/** 记录可以还原成对应的清单快照（用于接管/找回流程）。 */
private fun UpdateDecision.Record.toManifest(): UpdateDecision.Manifest =
    UpdateDecision.Manifest(version, url, sha256)
