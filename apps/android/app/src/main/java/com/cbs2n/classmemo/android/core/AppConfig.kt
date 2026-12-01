package com.cbs2n.classmemo.android.core

import com.cbs2n.classmemo.android.BuildConfig
import java.net.URI

/**
 * Android 端唯一允许访问的站点。
 *
 * 地址在构建时固定，运行期不允许网页把它改到别的域名。
 * 这样即使站内出现恶意链接或 XSS，也无法把整个 WebView 导航到钓鱼站。
 */
class AppConfig private constructor(
    val baseUrl: String,
) {
    val urlPolicy = UrlPolicy(baseUrl)
    val homeUrl: String = baseUrl.trimEnd('/') + "/"

    companion object {
        fun production(): AppConfig = create(BuildConfig.APP_BASE_URL)

        fun create(raw: String): AppConfig {
            val normalized = raw.trim().trimEnd('/')
            val uri = runCatching { URI(normalized) }.getOrNull()
            require(uri != null && uri.scheme in setOf("http", "https") && !uri.host.isNullOrBlank()) {
                "APP_BASE_URL 必须是完整的 http(s) 地址"
            }
            require(uri.rawUserInfo == null) { "APP_BASE_URL 不能包含用户名或密码" }
            require(uri.rawQuery == null && uri.rawFragment == null) {
                "APP_BASE_URL 不能包含查询参数或锚点"
            }
            return AppConfig(normalized)
        }
    }
}
