package com.cbs2n.classmemo.android.core

import android.content.Context
import com.cbs2n.classmemo.android.BuildConfig
import java.net.URI

/**
 * Android 端唯一允许访问的站点。
 *
 * 地址优先取用户运行时保存的 SharedPreferences；没有时回落到**编译期默认值**
 * （站内分发版构建时注入，公开版为空串）——源码与公开 APK 里都不包含真实地址。
 */
class AppConfig private constructor(
    val baseUrl: String,
) {
    val urlPolicy = UrlPolicy(baseUrl)
    val homeUrl: String = baseUrl.trimEnd('/') + "/"

    companion object {
        private const val PREFS = "classmemo.server"
        private const val KEY_BASE_URL = "baseUrl"

        fun load(context: Context): AppConfig? {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            return fromStored(prefs.getString(KEY_BASE_URL, null))
        }

        fun save(context: Context, raw: String): AppConfig {
            val config = create(raw)
            val saved = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_BASE_URL, config.baseUrl)
                .commit()
            if (!saved) throw IllegalStateException("服务器地址保存失败，请重试")
            return config
        }

        fun fromStored(raw: String?): AppConfig? {
            // 老用户升级：SharedPreferences 里通常没有地址（老版是编译期内置的），
            // 回落到编译期默认值；公开版该值为空 → 仍需用户手填。
            val candidate = raw?.takeIf { it.isNotBlank() } ?: BuildConfig.APP_DEFAULT_BASE
            if (candidate.isBlank()) return null
            return runCatching { create(candidate) }.getOrNull()
        }

        fun create(raw: String): AppConfig {
            val normalized = raw.trim().trimEnd('/')
            val uri = runCatching { URI(normalized) }.getOrNull()
            require(uri != null && uri.scheme == "https" && !uri.host.isNullOrBlank()) {
                "服务器地址必须是完整的 https 地址"
            }
            require(uri.rawUserInfo == null) { "服务器地址不能包含用户名或密码" }
            require(uri.rawQuery == null && uri.rawFragment == null) {
                "服务器地址不能包含查询参数或锚点"
            }
            return AppConfig(normalized)
        }
    }
}
