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
import java.security.MessageDigest
import java.util.concurrent.Executors

/**
 * 客户端自动更新：读取 /downloads/android.json，下载 APK 并在 SHA-256 校验通过后拉起安装器。
 * 下载 ID、版本、URL 和预期哈希全部持久化；应用重启后仍以最新清单为准恢复或清理记录。
 */
class UpdateChecker(
    private val context: Context,
    private val config: AppConfig,
) {
    private val executor = Executors.newSingleThreadExecutor()
    private val checkLock = Any()

    @Volatile
    private var receiver: BroadcastReceiver? = null

    @Volatile
    private var checking = false

    private val prefs: SharedPreferences
        get() = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private data class Manifest(
        val version: String,
        val url: String,
        val sha256: String,
    )

    private data class DownloadRecord(
        val id: Long,
        val version: String,
        val url: String,
        val sha256: String,
    )

    fun check(force: Boolean = false) {
        val now = System.currentTimeMillis()
        val hasRecord = prefs.getLong(KEY_DOWNLOAD_ID, -1L) > 0L
        if (!force && !hasRecord && now - prefs.getLong(KEY_LAST_CHECK, 0L) < INTERVAL_MS) return
        synchronized(checkLock) {
            if (checking) return
            checking = true
        }
        prefs.edit().putLong(KEY_LAST_CHECK, now).apply()

        executor.execute {
            try {
                val manifest = fetchManifest() ?: return@execute
                if (!newer(manifest.version, currentVersion())) {
                    cancelRecord()
                    return@execute
                }
                if (!validSha256(manifest.sha256)) {
                    cancelRecord()
                    toast("更新包缺少有效 SHA-256，已取消自动下载和安装")
                    return@execute
                }
                resumeOrDownload(manifest)
            } catch (_: Exception) {
                // 离线或服务端不可达时保持现状；已有下载也只能在下一次拿到可信清单后安装。
            } finally {
                synchronized(checkLock) { checking = false }
            }
        }
    }

    private fun fetchManifest(): Manifest? {
        val endpoint = config.homeUrl.trimEnd('/') + "/downloads/android.json"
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
            if (!safeVersion(version) || rawUrl.isEmpty()) return null
            val absolute = resolveApkUrl(rawUrl) ?: return null
            Manifest(version, absolute, sha256)
        } finally {
            conn.disconnect()
        }
    }

    private fun currentVersion(): String = try {
        context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty()
    } catch (_: Exception) {
        ""
    }

    private fun safeVersion(version: String): Boolean =
        version.isNotEmpty() && version.length <= 64 &&
            version.all { it.isLetterOrDigit() || it == '.' || it == '_' || it == '-' } &&
            !version.contains("..")

    private fun validSha256(value: String): Boolean =
        value.length == 64 && value.all { it in '0'..'9' || it in 'a'..'f' }

    /** 只允许配置服务器同源的 http(s) 下载地址，拒绝 userinfo、fragment 和目录穿越。 */
    private fun resolveApkUrl(raw: String): String? {
        return try {
        if (raw.contains('\\') || raw.contains('%') || raw.contains("..") ||
            raw.contains("/./") || raw.endsWith("/.")
        ) return null
        val base = URI(config.homeUrl.trimEnd('/') + "/")
        val resolved = base.resolve(raw)
        val basePort = if (base.port >= 0) base.port else defaultPort(base.scheme)
        val resolvedPort = if (resolved.port >= 0) resolved.port else defaultPort(resolved.scheme)
        val valid = resolved.scheme in setOf("http", "https") &&
            resolved.scheme == base.scheme && resolved.host.equals(base.host, ignoreCase = true) &&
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

    private fun sha256Matches(apk: File, expected: String): Boolean {
        if (!validSha256(expected) || !apk.isFile) return false
        return try {
            val digest = MessageDigest.getInstance("SHA-256")
            apk.inputStream().use { input ->
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    if (n > 0) digest.update(buf, 0, n)
                }
            }
            val actual = digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
            MessageDigest.isEqual(actual.toByteArray(), expected.toByteArray())
        } catch (_: Exception) {
            false
        }
    }

    private fun loadRecord(): DownloadRecord? {
        val id = prefs.getLong(KEY_DOWNLOAD_ID, -1L)
        val version = prefs.getString(KEY_DOWNLOAD_VERSION, "").orEmpty()
        val url = prefs.getString(KEY_DOWNLOAD_URL, "").orEmpty()
        val sha256 = prefs.getString(KEY_DOWNLOAD_SHA256, "").orEmpty()
        if (id <= 0L && version.isEmpty() && url.isEmpty() && sha256.isEmpty()) return null
        if (id <= 0L || !safeVersion(version) || url.isEmpty() || !validSha256(sha256)) {
            clearRecord()
            return null
        }
        return DownloadRecord(id, version, url, sha256)
    }

    private fun saveRecord(record: DownloadRecord): Boolean = prefs.edit()
        .putLong(KEY_DOWNLOAD_ID, record.id)
        .putString(KEY_DOWNLOAD_VERSION, record.version)
        .putString(KEY_DOWNLOAD_URL, record.url)
        .putString(KEY_DOWNLOAD_SHA256, record.sha256)
        .remove(KEY_INSTALL_PROMPTED)
        .commit()

    private fun clearRecord() {
        prefs.edit()
            .remove(KEY_DOWNLOAD_ID)
            .remove(KEY_DOWNLOAD_VERSION)
            .remove(KEY_DOWNLOAD_URL)
            .remove(KEY_DOWNLOAD_SHA256)
            .apply()
    }

    private fun cancelRecord() {
        val record = loadRecord()
        if (record != null) {
            downloadManager()?.remove(record.id)
            apkFile(record.version).delete()
        }
        clearRecord()
    }

    private fun downloadManager(): DownloadManager? =
        ContextCompat.getSystemService(context, DownloadManager::class.java)

    private fun resumeOrDownload(manifest: Manifest) {
        val manager = downloadManager() ?: return
        val record = loadRecord()
        if (record != null) {
            if (record.version != manifest.version || record.url != manifest.url ||
                record.sha256 != manifest.sha256
            ) {
                manager.remove(record.id)
                apkFile(record.version).delete()
                clearRecord()
            } else {
                when (downloadStatus(manager, record.id)) {
                    DownloadManager.STATUS_SUCCESSFUL -> {
                        verifyAndInstall(record.version, record.sha256)
                        return
                    }
                    DownloadManager.STATUS_PENDING,
                    DownloadManager.STATUS_RUNNING,
                    DownloadManager.STATUS_PAUSED -> {
                        watchDownload()
                        return
                    }
                    DownloadManager.STATUS_FAILED -> {
                        apkFile(record.version).delete()
                        clearRecord()
                        toast("客户端下载失败，请稍后重试")
                        return
                    }
                    STATUS_QUERY_FAILED -> return
                    null -> {
                        clearRecord()
                        toast("下载记录已失效，请重新检查更新")
                        return
                    }
                    else -> {
                        clearRecord()
                        return
                    }
                }
            }
        }
        startNewDownload(manifest)
    }

    private fun downloadStatus(manager: DownloadManager, id: Long): Int? = try {
        manager.query(DownloadManager.Query().setFilterById(id)).use { cursor ->
            if (!cursor.moveToFirst()) return@use null
            val column = cursor.getColumnIndex(DownloadManager.COLUMN_STATUS)
            if (column < 0) null else cursor.getInt(column)
        }
    } catch (_: Exception) {
        STATUS_QUERY_FAILED
    }

    /** 非递归状态机：坏包只删除并提示，绝不在调用栈里再次调用下载。 */
    private fun startNewDownload(manifest: Manifest) {
        val target = apkFile(manifest.version)
        if (target.isFile && target.length() > 0L) {
            if (sha256Matches(target, manifest.sha256)) {
                promptInstaller(target, manifest.version, manifest.sha256)
            } else {
                if (!target.delete() && target.exists()) {
                    toast("旧安装包无法替换，请清理下载目录后重试")
                    return
                }
                enqueue(manifest)
            }
            return
        }
        if (target.exists() && !target.delete() && target.exists()) {
            toast("旧安装包无法替换，请清理下载目录后重试")
            return
        }
        enqueue(manifest)
    }

    private fun enqueue(manifest: Manifest) {
        val manager = downloadManager() ?: return
        val fileName = "ClassMemo-Android-${manifest.version}.apk"
        try {
            val request = DownloadManager.Request(Uri.parse(manifest.url))
                .setTitle(fileName)
                .setDescription(context.getString(R.string.download_description))
                .setMimeType("application/vnd.android.package-archive")
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                .setAllowedOverMetered(true)
                .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, fileName)
            val id = manager.enqueue(request)
            val record = DownloadRecord(id, manifest.version, manifest.url, manifest.sha256)
            if (!saveRecord(record)) {
                manager.remove(id)
                apkFile(manifest.version).delete()
                toast("无法保存下载记录，已取消自动更新")
                return
            }
            watchDownload()
            toast("正在下载客户端新版 ${manifest.version}")
            // enqueue 后立刻完成的下载可能早于广播注册，主动查一次状态补齐这个窗口。
            handleDownloadComplete(id)
        } catch (_: Exception) {
            toast("客户端下载失败，请稍后重试")
        }
    }

    private fun watchDownload() {
        if (receiver != null) return
        val r = object : BroadcastReceiver() {
            override fun onReceive(ctx: Context, intent: Intent) {
                val id = intent.getLongExtra(DownloadManager.EXTRA_DOWNLOAD_ID, -1L)
                if (id <= 0L || id != prefs.getLong(KEY_DOWNLOAD_ID, -1L)) return
                executor.execute { handleDownloadComplete(id) }
            }
        }
        try {
            ContextCompat.registerReceiver(
                context,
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
        val manager = downloadManager() ?: return
        val record = loadRecord() ?: return
        if (record.id != id) return
        when (downloadStatus(manager, record.id)) {
            DownloadManager.STATUS_SUCCESSFUL -> verifyAndInstall(record.version, record.sha256)
            DownloadManager.STATUS_FAILED -> {
                apkFile(record.version).delete()
                clearRecord()
                toast("客户端下载失败，请稍后重试")
            }
            null -> {
                clearRecord()
                toast("下载记录已失效，请重新检查更新")
            }
            STATUS_QUERY_FAILED -> Unit
            else -> Unit
        }
    }

    private fun verifyAndInstall(version: String, sha256: String) {
        val apk = apkFile(version)
        if (!apk.isFile || apk.length() <= 0L) {
            apk.delete()
            cancelRecord()
            toast("安装包不完整，已清理下载记录，请重新下载")
            return
        }
        if (!sha256Matches(apk, sha256)) {
            apk.delete()
            cancelRecord()
            toast("安装包 SHA-256 校验失败，已丢弃；请重新检查更新")
            return
        }
        promptInstaller(apk, version, sha256)
    }

    private fun promptInstaller(apk: File, version: String, sha256: String) {
        val promptKey = "$version:$sha256"
        if (prefs.getString(KEY_INSTALL_PROMPTED, "") == promptKey) return
        post {
            if (launchInstaller(apk)) {
                prefs.edit().putString(KEY_INSTALL_PROMPTED, promptKey).apply()
            }
        }
    }

    /** 必须在主线程调用；只有真正打开安装器后才记录，避免权限设置页吞掉后续重试。 */
    private fun launchInstaller(apk: File): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
            !context.packageManager.canRequestPackageInstalls()
        ) {
            toastNow("请在系统设置里允许本应用安装未知应用")
            try {
                context.startActivity(
                    Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES)
                        .setData(Uri.parse("package:${context.packageName}"))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            } catch (_: Exception) {
                toastNow("无法打开未知应用安装设置")
            }
            return false
        }
        val installUri = try {
            FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apk)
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
            context.startActivity(install)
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
        Toast.makeText(context, message, Toast.LENGTH_LONG).show()
    }

    private fun post(block: () -> Unit) {
        android.os.Handler(android.os.Looper.getMainLooper()).post(block)
    }

    companion object {
        private const val PREFS = "classmemo.update"
        private const val KEY_LAST_CHECK = "lastCheck"
        private const val KEY_DOWNLOAD_ID = "downloadId"
        private const val KEY_DOWNLOAD_VERSION = "downloadVersion"
        private const val KEY_DOWNLOAD_URL = "downloadUrl"
        private const val KEY_DOWNLOAD_SHA256 = "downloadSha256"
        private const val KEY_INSTALL_PROMPTED = "installPrompted"
        private const val STATUS_QUERY_FAILED = -1000
        private const val INTERVAL_MS = 30 * 60 * 1000L

        /** 3.6.22 > 3.6.21；支持 v 前缀与不同段数。 */
        internal fun newer(latest: String, current: String): Boolean {
            val a = latest.trim().trimStart('v', 'V').split('.').map { it.toIntOrNull() ?: 0 }
            val b = current.trim().trimStart('v', 'V').split('.').map { it.toIntOrNull() ?: 0 }
            for (i in 0 until maxOf(a.size, b.size)) {
                val av = a.getOrElse(i) { 0 }
                val bv = b.getOrElse(i) { 0 }
                if (av != bv) return av > bv
            }
            return false
        }
    }
}
