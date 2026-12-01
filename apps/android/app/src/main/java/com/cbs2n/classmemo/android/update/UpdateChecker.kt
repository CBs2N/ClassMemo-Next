package com.cbs2n.classmemo.android.update

import android.app.DownloadManager
import android.content.Context
import android.net.Uri
import android.os.Environment
import android.widget.Toast
import androidx.core.content.ContextCompat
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
                post { download(apkUrl, latest) }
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
            post { Toast.makeText(context, "新版 $version 已下载，请在下载目录安装", Toast.LENGTH_LONG).show() }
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
            manager.enqueue(request)
            post { Toast.makeText(context, "正在下载客户端新版 $version", Toast.LENGTH_LONG).show() }
        } catch (_: Exception) {
            // 下载失败不影响当前版本使用
        }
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
