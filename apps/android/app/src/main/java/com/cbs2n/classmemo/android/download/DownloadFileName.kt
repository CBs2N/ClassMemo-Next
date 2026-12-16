package com.cbs2n.classmemo.android.download

import java.net.URI
import java.net.URLDecoder
import java.nio.charset.StandardCharsets

/** 从响应头/URL 推导安全、可读的下载文件名（纯函数，便于单测）。 */
object DownloadFileName {
    private val RFC5987 = Regex("""filename\*\s*=\s*UTF-8''([^;]+)""", RegexOption.IGNORE_CASE)
    private val PLAIN = Regex("""filename\s*=\s*(?:"([^"]*)"|([^";]+))""", RegexOption.IGNORE_CASE)
    private val ILLEGAL = Regex("""[\\/:*?"<>|\u0000-\u001f]""")
    private const val MAX_LENGTH = 120

    fun resolve(
        url: String,
        contentDisposition: String?,
        mimeType: String?,
    ): String {
        val headerName = contentDisposition?.let(::fromDisposition)
        val urlName = runCatching {
            URI(url).rawPath?.substringAfterLast('/')?.takeIf { it.isNotBlank() }
        }.getOrNull()?.let(::decode)
        val fallbackExt = mimeType?.substringAfterLast('/', "")?.takeIf { it.matches(Regex("[A-Za-z0-9]{1,8}")) }
        val raw = headerName ?: urlName ?: ("classmemo-download" + fallbackExt?.let { ".$it" }.orEmpty())
        return sanitize(raw)
    }

    fun sanitize(raw: String): String {
        val cleaned = raw
            .replace(ILLEGAL, "_")
            .replace(Regex("""\s+"""), " ")
            .trim()
            .trim('.')
            .take(MAX_LENGTH)
            .trim()
        if (cleaned.isBlank() || cleaned == "." || cleaned == "..") return "classmemo-download"
        return cleaned
    }

    private fun fromDisposition(header: String): String? {
        RFC5987.find(header)?.groupValues?.getOrNull(1)?.let { return decode(it.trim()) }
        val match = PLAIN.find(header) ?: return null
        return (match.groups[1] ?: match.groups[2])?.value?.trim()?.takeIf { it.isNotBlank() }
    }

    private fun decode(value: String): String = runCatching {
        // 响应头里的 '+' 是普通字符，不是空格。
        URLDecoder.decode(value.replace("+", "%2B"), StandardCharsets.UTF_8.name())
    }.getOrDefault(value)
}
