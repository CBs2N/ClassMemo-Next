package com.cbs2n.classmemo.android.core

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts

/**
 * 把网页的 <input type=file> 接到系统文件选择器。
 *
 * WebView 的 FileChooserParams 已经正确带上 accept / multiple，优先直接使用；
 * 只有构造 Intent 失败时才退回到通用文件选择。
 */
class FileChooserHandler(activity: ComponentActivity) {
    private var callback: ValueCallback<Array<Uri>>? = null

    private val launcher = activity.registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) { result ->
        val pending = callback
        callback = null
        if (pending == null) return@registerForActivityResult
        if (result.resultCode != Activity.RESULT_OK) {
            pending.onReceiveValue(null)
            return@registerForActivityResult
        }
        pending.onReceiveValue(extractUris(result.resultCode, result.data))
    }

    fun show(
        params: WebChromeClient.FileChooserParams,
        onResult: ValueCallback<Array<Uri>>,
    ): Boolean {
        callback?.onReceiveValue(null)
        callback = onResult

        val intent = runCatching { params.createIntent() }
            .getOrElse {
                Intent(Intent.ACTION_GET_CONTENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
            }
        return try {
            launcher.launch(intent)
            true
        } catch (_: Exception) {
            callback = null
            onResult.onReceiveValue(null)
            false
        }
    }

    fun cancelPending() {
        callback?.onReceiveValue(null)
        callback = null
    }

    private fun extractUris(resultCode: Int, data: Intent?): Array<Uri>? {
        if (resultCode != Activity.RESULT_OK || data == null) return null
        data.clipData?.let { clip ->
            if (clip.itemCount == 0) return null
            return Array(clip.itemCount) { index -> clip.getItemAt(index).uri }
        }
        return data.data?.let { arrayOf(it) }
    }
}
