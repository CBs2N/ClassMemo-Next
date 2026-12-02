package com.cbs2n.classmemo.android.update

import android.app.DownloadManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import java.io.File
import com.cbs2n.classmemo.android.R
import com.cbs2n.classmemo.android.core.AppConfig
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.Executors

/**
 * 客户端自动更新：启动时对比 /downloads/android.json 与本机 versionName，
 * 有新版就把 APK 静默下载到公共下载目录；系统通知栏会提示安装。
 * 30 分钟内只检查一次，避免每次切回应用都发请求。
 */
class UpdateChecker(
    private val context: Context,
    private val config: AppConfig,
) {
    private val executor = Executors.newSingleThreadExecutor()
    private var receiver: BroadcastReceiver? = null
    private var lastDownloadId: Long = -1L
    private var lastDownloadVersion: String = ""

    fun check(force: Boolean = false) {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val now = System.currentTimeMillis()
        if (!force && now - prefs.getLong(KEY_LAST_CHECK, 0) < INTERVAL_MS) return
        prefs.edit().putLong(KEY_LAST_CHECK, now).apply()

        executor.execute {
            try {
                val endpoint = config.homeUrl.trimEnd('/') + "/downloads/android.json"
                val conn = URL(endpoint).openConnection() as HttpURLConnection
                conn.connectTimeout = 5000
                conn.readTimeout = 8000
                val body = conn.inputStream.bufferedReader().use { it.readText() }
                conn.disconnect()
                val obj = JSONObject(body)
                val latest = obj.optString("version", "").trim()
                val apkUrl = obj.optString("url", "").trim()
                val current = try {
                    context.packageManager.getPackageInfo(context.packageName, 0).versionName.orEmpty()
                } catch (_: Exception) { "" }
                if (latest.isEmpty() || apkUrl.isEmpty() || !newer(latest, current)) return@execute
                val absolute = resolveApkUrl(apkUrl)
                if (absolute.isEmpty()) return@execute
                post { download(absolute, latest) }
            } catch (_: Exception) {
                // 离线 / 服务端不可达时静默跳过，不影响正常使用
            }
        }
    }

    private fun download(apkUrl: String, version: String) {
        val fileName = "ClassMemo-Android-$version.apk"
        val target = java.io.File(
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
            fileName,
        )
        if (target.exists() && target.length() > 1024) {
            // 之前已经下好过：直接拉起安装器，不再让用户自己去文件管理器找。
            post { launchInstaller(Uri.fromFile(target), version, fromDownloadManager = false) }
            return
        }
        val uri = Uri.parse(apkUrl)
        val request = DownloadManager.Request(uri)
            .setTitle(fileName)
            .setDescription(context.getString(R.string.download_description))
            .setMimeType("application/vnd.android.package-archive")
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            .setAllowedOverMetered(true)
            .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, fileName)
        try {
            val manager = ContextCompat.getSystemService(context, DownloadManager::class.java)
            if (manager == null) return
            val id = manager.enqueue(request)
            lastDownloadId = id
            lastDownloadVersion = version
            watchDownload()
            post { Toast.makeText(context, "正在下载客户端新版 $version", Toast.LENGTH_LONG).show() }
        } catch (_: Exception) {
            // 下载失败不影响当前版本使用
        }
    }

    /** android.json 里的 url 可能是相对路径；DownloadManager 只接受完整 http(s) 地址。 */
    private fun resolveApkUrl(raw: String): String {
        val url = raw.trim()
        if (url.startsWith("http://") || url.startsWith("https://")) return url
        val base = config.homeUrl.trimEnd('/')
        return if (url.startsWith("/")) base + url else "$base/$url"
    }

    /** 拉起系统安装器；文件走 FileProvider，避免 Android 7+ 的 FileUriExposedException。 */
    private fun launchInstaller(uri: Uri, version: String, fromDownloadManager: Boolean) {
        // Android 8+ 需要用户先允许「安装未知应用」
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O &&
            !context.packageManager.canRequestPackageInstalls()
        ) {
            Toast.makeText(context, "请在系统设置里允许本应用安装未知应用", Toast.LENGTH_LONG).show()
            try {
                context.startActivity(
                    Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES)
                        .setData(Uri.parse("package:${context.packageName}"))
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            } catch (_: Exception) {
                // 打不开设置页也只能让用户手动安装
            }
            return
        }
        val apk = File(
            Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
            "ClassMemo-Android-$version.apk",
        )
        val installUri = if (fromDownloadManager) {
            uri
        } else {
            try {
                FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apk)
            } catch (_: Exception) {
                Toast.makeText(context, "安装包路径不可用，请重新下载", Toast.LENGTH_LONG).show()
                return
            }
        }
        val install = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(installUri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        try {
            context.startActivity(install)
            Toast.makeText(context, "正在启动安装程序…", Toast.LENGTH_SHORT).show()
        } catch (_: Exception) {
            Toast.makeText(context, "无法自动打开安装器，请到下载目录手动安装", Toast.LENGTH_LONG).show()
        }
    }

    /**
     * 监听下载完成：系统 DownloadManager 只弹通知，不会自动安装，
     * 这里收到完成广播后直接拉起系统安装器。
     */
    private fun watchDownload() {
        if (receiver != null) return
        val r = object : BroadcastReceiver() {
            override fun onReceive(ctx: Context, intent: Intent) {
                val id = intent.getLongExtra(DownloadManager.EXTRA_DOWNLOAD_ID, -1L)
                if (id <= 0 || id != lastDownloadId) return
                val dm = ctx.getSystemService(Context.DOWNLOAD_SERVICE) as? DownloadManager ?: return
                val uri = dm.getUriForDownloadedFile(id) ?: return
                val version = lastDownloadVersion
                val apk = File(
                    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                    "ClassMemo-Android-$version.apk",
                )
                if (!apk.exists() || apk.length() < 1024) {
                    Toast.makeText(ctx, "安装包不完整，请重新下载", Toast.LENGTH_LONG).show()
                    return
                }
                launchInstaller(uri, version, fromDownloadManager = true)
            }
        }
        receiver = r
        ContextCompat.registerReceiver(
            context,
            r,
            IntentFilter(DownloadManager.ACTION_DOWNLOAD_COMPLETE),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )
    }

    private fun post(block: () -> Unit) {
        android.os.Handler(android.os.Looper.getMainLooper()).post(block)
    }

    companion object {
        private const val PREFS = "classmemo.update"
        private const val KEY_LAST_CHECK = "lastCheck"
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
