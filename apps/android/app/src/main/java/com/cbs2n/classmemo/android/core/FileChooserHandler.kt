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
        val data = result.data
        val clip = data?.clipData
        val items = clip?.let { List(it.itemCount) { index -> it.getItemAt(index).uri } }.orEmpty()
        pending.onReceiveValue(selectedFiles(items, data?.data)?.toTypedArray())
    }

    fun show(
        params: WebChromeClient.FileChooserParams,
        onResult: ValueCallback<Array<Uri>>,
    ): Boolean {
        if (callback != null) {
            onResult.onReceiveValue(null)
            return true
        }
        callback = onResult

        val intent = runCatching { params.createIntent() }
            .getOrElse {
                Intent(Intent.ACTION_GET_CONTENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE)
            }
        return try {
            launcher.launch(intent)
            true
        } catch (_: Exception) {
            callback = null
            onResult.onReceiveValue(null)
            // 已经交付取消结果，返回 false 会让 WebView 再次取消同一回调。
            true
        }
    }

    fun cancelPending() {
        val pending = callback
        callback = null
        pending?.onReceiveValue(null)
    }
}

/** 部分选择器会同时返回单项和多项，文本项没有 URI。 */
internal fun <T : Any> selectedFiles(items: List<T?>, single: T?): List<T>? =
    items.filterNotNull().takeIf { it.isNotEmpty() } ?: single?.let { listOf(it) }
