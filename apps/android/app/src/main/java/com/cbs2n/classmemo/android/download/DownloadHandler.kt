package com.cbs2n.classmemo.android.download

import android.Manifest
import android.app.DownloadManager
import android.content.Context
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.webkit.CookieManager
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import com.cbs2n.classmemo.android.R
import com.cbs2n.classmemo.android.core.AppConfig

/**
 * 站内附件下载。
 *
 * Android 10+ 由系统 DownloadManager 写入公共下载目录，不需要存储权限；
 * Android 8/9 在用户首次下载时再申请权限，避免启动即要权限。
 */
class DownloadHandler(
    private val activity: ComponentActivity,
) {
    /** 服务器地址可以在运行时变更（见 [updateConfig]），所以这里不是 val。 */
    private lateinit var config: AppConfig

    private data class Pending(
        val url: String,
        val userAgent: String,
        val contentDisposition: String?,
        val mimeType: String?,
    )

    private var pending: Pending? = null

    private val permissionLauncher = activity.registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        val request = pending
        pending = null
        if (granted && request != null) download(request.url, request.userAgent, request.contentDisposition, request.mimeType)
        else if (!granted) toast(R.string.download_need_storage)
    }

    /**
     * 【P2-9】服务器地址变更后同步新的同源策略，
     * 否则新站点上的附件会被当成站外链接直接拦掉。
     */
    fun updateConfig(config: AppConfig) {
        this.config = config
    }

    fun download(url: String, userAgent: String, contentDisposition: String?, mimeType: String?) {
        if (!config.urlPolicy.isInternal(url)) {
            toast(R.string.download_only_internal)
            return
        }
        val request = Pending(url, userAgent, contentDisposition, mimeType)
        if (needsLegacyPermission() && !hasLegacyPermission()) {
            pending = request
            permissionLauncher.launch(Manifest.permission.WRITE_EXTERNAL_STORAGE)
            return
        }
        enqueue(request)
    }

    private fun enqueue(request: Pending) {
        try {
            enqueueRequest(request)
            toast(R.string.download_started)
        } catch (_: Exception) {
            // 公共下载目录不可用时，构造请求就可能失败。
            toast(R.string.download_failed)
        }
    }

    private fun enqueueRequest(request: Pending) {
        val uri = Uri.parse(request.url)
        val mime = request.mimeType
            ?.takeIf { it.isNotBlank() && it != "application/octet-stream" }
            ?: MimeTypeMap.getSingleton()
                .getMimeTypeFromExtension(MimeTypeMap.getFileExtensionFromUrl(request.url).lowercase())
        val fileName = DownloadFileName.resolve(request.url, request.contentDisposition, mime)

        val downloadRequest = DownloadManager.Request(uri)
            .setTitle(fileName)
            .setDescription(activity.getString(R.string.download_description))
            .setMimeType(mime)
            .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            .setAllowedOverMetered(true)
            .setAllowedOverRoaming(false)
            .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, fileName)

        CookieManager.getInstance().getCookie(request.url)?.let {
            downloadRequest.addRequestHeader("Cookie", it)
        }
        downloadRequest.addRequestHeader("User-Agent", request.userAgent)
        downloadRequest.addRequestHeader("Referer", config.homeUrl)

        val manager = activity.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
        manager.enqueue(downloadRequest)
    }

    private fun needsLegacyPermission(): Boolean = Build.VERSION.SDK_INT < Build.VERSION_CODES.Q

    private fun hasLegacyPermission(): Boolean = ContextCompat.checkSelfPermission(
        activity,
        Manifest.permission.WRITE_EXTERNAL_STORAGE,
    ) == PackageManager.PERMISSION_GRANTED

    private fun toast(resId: Int) {
        Toast.makeText(activity, resId, Toast.LENGTH_SHORT).show()
    }
}
