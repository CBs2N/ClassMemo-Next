package com.cbs2n.classmemo.android.core

import java.net.URI
import java.util.Locale

/**
 * 判断一个 URL 是否属于班级平台。
 *
 * 只比较 host + 有效端口，不用 startsWith：`example.com.evil.com`
 * 这类后缀攻击在字符串前缀比较下很容易混过去。
 */
class UrlPolicy(baseUrl: String) {
    private val host: String
    private val scheme: String
    private val port: Int

    init {
        val base = URI(baseUrl)
        require(base.scheme in SUPPORTED_SCHEMES && !base.host.isNullOrBlank()) {
            "非法基准地址：$baseUrl"
        }
        scheme = base.scheme.lowercase(Locale.ROOT)
        host = base.host.lowercase(Locale.ROOT).trimEnd('.')
        port = effectivePort(base)
    }

    fun isWebUrl(raw: String): Boolean {
        val uri = parse(raw) ?: return false
        return uri.scheme?.lowercase(Locale.ROOT) in SUPPORTED_SCHEMES
    }

    fun isInternal(raw: String): Boolean {
        val uri = parse(raw) ?: return false
        val candidateScheme = uri.scheme?.lowercase(Locale.ROOT) ?: return false
        val candidateHost = uri.host?.lowercase(Locale.ROOT)?.trimEnd('.') ?: return false
        if (candidateScheme !in SUPPORTED_SCHEMES || candidateHost != host) return false
        // 不允许从 https 降级到 http，即使 host 相同。
        if (scheme == "https" && candidateScheme != "https") return false
        return effectivePort(uri) == port
    }

    private fun parse(raw: String): URI? = runCatching { URI(raw) }.getOrNull()

    private fun effectivePort(uri: URI): Int = when {
        uri.port != -1 -> uri.port
        uri.scheme.equals("https", ignoreCase = true) -> 443
        else -> 80
    }

    private companion object {
        val SUPPORTED_SCHEMES = setOf("http", "https")
    }
}
