package com.cbs2n.classmemo.android.download

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Test

class DownloadFileNameTest {
    @Test
    fun `literal percent escapes survive one URL decoding pass`() {
        assertEquals("A%20B+C.pdf", DownloadFileName.resolve("https://example.test/A%2520B+C.pdf", null, null))
    }

    @Test
    fun `semicolon inside quoted filename is not a parameter boundary`() {
        assertEquals("语文;数学.pdf", DownloadFileName.resolve(
            "https://example.test/1", "attachment; filename=\"语文;数学.pdf\"; size=42", null,
        ))
    }

    @Test
    fun `rfc5987 chinese file name is decoded`() {
        val name = DownloadFileName.resolve(
            "https://example.test/api/attachment/1",
            "attachment; filename*=UTF-8''%E4%BD%9C%E4%B8%9A.pdf",
            "application/pdf",
        )
        assertEquals("作业.pdf", name)
    }

    @Test
    fun `plain quoted name is decoded`() {
        val name = DownloadFileName.resolve(
            "https://example.test/download",
            "attachment; filename=\"月考 成绩.xlsx\"",
            null,
        )
        assertEquals("月考 成绩.xlsx", name)
    }

    @Test
    fun `url is used when header is absent`() {
        val name = DownloadFileName.resolve(
            "https://example.test/files/%E9%80%9A%E7%9F%A5.docx?token=x",
            null,
            null,
        )
        assertEquals("通知.docx", name)
    }

    @Test
    fun `traversal and illegal characters are removed`() {
        val name = DownloadFileName.sanitize("../../evil:name?.apk")
        assertFalse(name.contains("/"))
        assertFalse(name.contains("\\"))
        assertFalse(name.contains(":"))
        assertFalse(name.contains("?"))
    }

    @Test
    fun `blank header falls back safely`() {
        val name = DownloadFileName.sanitize("   ")
        assertEquals("classmemo-download", name)
    }
}
