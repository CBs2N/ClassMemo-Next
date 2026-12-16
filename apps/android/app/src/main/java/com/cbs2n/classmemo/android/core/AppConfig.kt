package com.cbs2n.classmemo.android.core

import android.content.Context
import com.cbs2n.classmemo.android.BuildConfig
import java.net.URI
import java.util.Locale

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

    /**
     * 读取已保存地址的结果。
     *
     * 旧实现用 runCatching{}.getOrNull() 把失败静默吞成 null，
     * 调用方只能「再弹一次设置页」，用户完全不知道为什么地址不能用。
     * 现在把原因一起带出来，界面必须显示它。
     */
    sealed interface LoadResult {
        /** 地址可用。 */
        data class Ok(val config: AppConfig) : LoadResult

        /** 没有任何可用地址（首次使用 / 公开版没有编译期默认值）→ 需要用户填写。 */
        object Missing : LoadResult

        /**
         * 已保存的地址非法 → reason 是可以直接显示给用户的原因，
         * raw 是原始输入，回填到输入框里方便用户改。
         */
        data class Invalid(val reason: String, val raw: String) : LoadResult
    }

    companion object {
        private const val PREFS = "classmemo.server"
        private const val KEY_BASE_URL = "baseUrl"

        /** 读取运行时保存的地址；失败时必须把 [LoadResult.Invalid.reason] 显示给用户。 */
        fun load(context: Context): LoadResult {
            val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            return loadFrom(prefs.getString(KEY_BASE_URL, null))
        }

        /** 从原始字符串解析地址；解析失败时给出原因，不再静默返回 null。 */
        fun loadFrom(raw: String?): LoadResult {
            // 老用户升级：SharedPreferences 里通常没有地址（老版是编译期内置的），
            // 回落到编译期默认值；公开版该值为空 → 仍需用户手填。
            val candidate = raw?.takeIf { it.isNotBlank() } ?: BuildConfig.APP_DEFAULT_BASE
            if (candidate.isBlank()) return LoadResult.Missing
            return try {
                LoadResult.Ok(create(candidate))
            } catch (e: Exception) {
                LoadResult.Invalid(e.message ?: "服务器地址无效", candidate)
            }
        }

        /** 兼容旧调用：解析不出地址时返回 null。 */
        fun fromStored(raw: String?): AppConfig? = (loadFrom(raw) as? LoadResult.Ok)?.config

        fun save(context: Context, raw: String): AppConfig {
            val config = create(raw)
            val saved = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                .edit()
                .putString(KEY_BASE_URL, config.baseUrl)
                .commit()
            if (!saved) throw IllegalStateException("服务器地址保存失败，请重试")
            return config
        }

        fun create(raw: String): AppConfig {
            val trimmed = raw.trim()
            val uri = runCatching { URI(trimmed) }.getOrNull()
            // 【P3-9】URI.getScheme() 保留用户输入的原样大小写，
            // 直接比较会把 "HTTPS://x.com" 判成非法地址 → 先转小写再比较。
            val scheme = uri?.scheme?.lowercase(Locale.ROOT)
            require(scheme == "https" && !uri?.host.isNullOrBlank()) {
                "服务器地址必须是完整的 https 地址"
            }
            val parsed = requireNotNull(uri)
            require(parsed.rawUserInfo == null) { "服务器地址不能包含用户名或密码" }
            require(parsed.rawQuery == null && parsed.rawFragment == null) {
                "服务器地址不能包含查询参数或锚点"
            }
            // scheme 统一成小写：URI 的 scheme 比较是大小写敏感的，
            // 留着 "HTTPS://" 会让后续的同源判断出现不一致。
            return AppConfig(normalizeScheme(trimmed.trimEnd('/')))
        }

        /**
         * 把地址里的 scheme 前缀统一成小写。
         *
         * URI 的 scheme 比较是大小写敏感的，"HTTPS://x.com" 留着大写前缀，
         * 会让后续的同源判断出现不一致。
         */
        private fun normalizeScheme(value: String): String {
            val separator = value.indexOf("://")
            if (separator <= 0) return value
            val scheme = value.substring(0, separator)
            if (scheme.any { !(it.isLetterOrDigit() || it == '+' || it == '.' || it == '-') }) {
                return value
            }
            return scheme.lowercase(Locale.ROOT) + value.substring(separator)
        }
    }
}
