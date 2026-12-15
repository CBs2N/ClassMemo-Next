package com.cbs2n.classmemo.android.core

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import com.cbs2n.classmemo.android.R

/** 站外链接只交给系统浏览器/拨号器处理，绝不在本应用 WebView 内打开。 */
class ExternalLinkHandler(private val context: Context) {
    fun open(uri: Uri): Boolean {
        val intent = when (uri.scheme?.lowercase()) {
            "http", "https" -> Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)
            "mailto", "tel" -> Intent(Intent.ACTION_VIEW, uri)
            else -> return false
        }
        return try {
            context.startActivity(intent)
            true
        } catch (_: ActivityNotFoundException) {
            Toast.makeText(context, R.string.no_app_for_link, Toast.LENGTH_SHORT).show()
            false
        } catch (_: SecurityException) {
            false
        }
    }
}
