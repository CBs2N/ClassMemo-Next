package com.cbs2n.classmemo.android.update

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

/**
 * 自动更新状态机与 SHA-256 强制校验的单元测试。
 *
 * 被测对象 [UpdateDecision] 是从 UpdateChecker 里抽出来的纯逻辑层，
 * 不依赖 Context / DownloadManager / Environment，因此可以在 JVM 上直接跑。
 */
class UpdateDecisionTest {

    private val manifest = UpdateDecision.Manifest(
        version = "3.6.31",
        url = "https://school.example.com/downloads/ClassMemo-Android-3.6.31.apk",
        sha256 = "a".repeat(64),
    )

    private fun record(
        id: Long = 100L,
        version: String = manifest.version,
        url: String = manifest.url,
        sha256: String = manifest.sha256,
    ) = UpdateDecision.Record(id, version, url, sha256)

    // ---------- 1. SHA-256 不匹配 → 不安装、文件被清理 ----------

    @Test
    fun `sha mismatch never installs`() {
        val action = UpdateDecision.decideExisting(
            UpdateDecision.STATUS_SUCCESSFUL,
            null,
            sha256Matches = false,
        )
        assertNotEquals(UpdateDecision.Action.INSTALL, action)
        assertEquals(UpdateDecision.Action.DISCARD_FILE_AND_RECORD, action)
    }

    @Test
    fun `sha mismatch deletes the apk file`() {
        val file = tempFile("mismatch.apk")
        file.writeText("not the expected apk")
        val deleted = UpdateDecision.discardTargetFile(
            file = file,
            hasDownloadId = true,
            failureReason = null,
            otherDownloadOnSamePath = false,
        )
        assertTrue("校验失败的安装包必须被清理", deleted)
        assertFalse(file.exists())
    }

    @Test
    fun `sha256 of a real file is verified`() {
        val file = tempFile("ok.apk")
        val content = "hello class memo"
        file.writeText(content)
        val expected = UpdateDecision.sha256Hex(content.toByteArray())
        assertTrue(UpdateDecision.isValidSha256(expected))
        assertTrue(UpdateDecision.sha256Matches(file, expected))
        assertFalse("哈希不一致必须判为不匹配", UpdateDecision.sha256Matches(file, "b".repeat(64)))
    }

    @Test
    fun `invalid expected hash never matches`() {
        val file = tempFile("bad.apk")
        file.writeText("x")
        assertFalse(UpdateDecision.sha256Matches(file, "not-a-hash"))
        assertFalse(UpdateDecision.sha256Matches(File("does-not-exist.apk"), "a".repeat(64)))
    }

    // ---------- 2. 记录与清单版本不匹配 → 丢弃旧记录重来 ----------

    @Test
    fun `record from another version is discarded and retried`() {
        val stale = record(version = "3.6.30")
        val action = UpdateDecision.decide(
            record = stale,
            manifest = manifest,
            status = UpdateDecision.STATUS_SUCCESSFUL,
            reason = null,
            sha256Matches = true,
        )
        assertFalse(UpdateDecision.matchesManifest(stale, manifest))
        assertEquals(UpdateDecision.Action.DISCARD_RECORD_AND_RETRY, action)
    }

    @Test
    fun `record with another url or hash is discarded`() {
        assertFalse(
            UpdateDecision.matchesManifest(
                record(url = "https://school.example.com/downloads/other.apk"),
                manifest,
            ),
        )
        assertFalse(UpdateDecision.matchesManifest(record(sha256 = "b".repeat(64)), manifest))
        assertTrue(UpdateDecision.matchesManifest(record(), manifest))
    }

    // ---------- 3. 状态分支互斥 ----------

    @Test
    fun `each download status takes its own path`() {
        assertEquals(
            UpdateDecision.Action.INSTALL,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_SUCCESSFUL, null, sha256Matches = true),
        )
        assertEquals(
            UpdateDecision.Action.DISCARD_FILE_AND_RECORD,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_SUCCESSFUL, null, sha256Matches = false),
        )
        assertEquals(
            UpdateDecision.Action.WAIT_FOR_DOWNLOAD,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_PENDING, null, sha256Matches = false),
        )
        assertEquals(
            UpdateDecision.Action.WAIT_FOR_DOWNLOAD,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_RUNNING, null, sha256Matches = false),
        )
        assertEquals(
            UpdateDecision.Action.WAIT_FOR_DOWNLOAD,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_PAUSED, null, sha256Matches = false),
        )
        assertEquals(
            UpdateDecision.Action.RETRY_DOWNLOAD,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_FAILED, 404, sha256Matches = false),
        )
        assertEquals(
            UpdateDecision.Action.KEEP_STATE,
            UpdateDecision.decideExisting(UpdateDecision.STATUS_QUERY_FAILED, null, sha256Matches = false),
        )
        assertEquals(
            UpdateDecision.Action.EXPIRE_RECORD,
            UpdateDecision.decideExisting(null, null, sha256Matches = false),
        )
    }

    @Test
    fun `record without download id is recovered instead of re-enqueued`() {
        val orphan = record(id = -1L)
        assertFalse(orphan.hasDownloadId)
        val action = UpdateDecision.decide(
            record = orphan,
            manifest = manifest,
            status = null,
            reason = null,
            sha256Matches = false,
        )
        assertEquals(UpdateDecision.Action.RECOVER_ORPHANED_DOWNLOAD, action)
    }

    // ---------- 4. 【P2-8】删除归属不变式 ----------

    @Test
    fun `apk owned by another download is never deleted`() {
        // 失败原因是 ERROR_FILE_ALREADY_EXISTS：文件属于别的 downloadId
        assertFalse(
            UpdateDecision.canDeleteTargetFile(
                hasDownloadId = true,
                failureReason = UpdateDecision.ERROR_FILE_ALREADY_EXISTS,
                otherDownloadOnSamePath = false,
            ),
        )
        // 还有别的任务在写同一条路径
        assertFalse(
            UpdateDecision.canDeleteTargetFile(
                hasDownloadId = true,
                failureReason = null,
                otherDownloadOnSamePath = true,
            ),
        )
        // 残缺记录：没有 downloadId，归属不明
        assertFalse(
            UpdateDecision.canDeleteTargetFile(
                hasDownloadId = false,
                failureReason = null,
                otherDownloadOnSamePath = false,
            ),
        )
        // 自己这次下载失败留下的半成品才可以删
        assertTrue(
            UpdateDecision.canDeleteTargetFile(
                hasDownloadId = true,
                failureReason = null,
                otherDownloadOnSamePath = false,
            ),
        )
    }

    @Test
    fun `a file belonging to another download survives a failed attempt`() {
        val file = tempFile("other.apk")
        file.writeText("downloaded by another id")
        val deleted = UpdateDecision.discardTargetFile(
            file = file,
            hasDownloadId = true,
            failureReason = UpdateDecision.ERROR_FILE_ALREADY_EXISTS,
            otherDownloadOnSamePath = false,
        )
        assertFalse("别的 downloadId 已经下好的安装包不能被删掉", deleted)
        assertTrue(file.exists())
    }

    @Test
    fun `adopting the other download is chosen when the file already exists`() {
        assertEquals(
            UpdateDecision.Action.ADOPT_EXISTING_DOWNLOAD,
            UpdateDecision.decideExisting(
                UpdateDecision.STATUS_FAILED,
                UpdateDecision.ERROR_FILE_ALREADY_EXISTS,
                sha256Matches = false,
            ),
        )
    }

    // ---------- 5. 基础校验 ----------

    @Test
    fun `version and hash validation`() {
        assertTrue(UpdateDecision.isSafeVersion("3.6.31"))
        assertFalse(UpdateDecision.isSafeVersion("3.6.31/../x"))
        assertFalse(UpdateDecision.isSafeVersion(""))
        assertTrue(UpdateDecision.isValidSha256("a".repeat(64)))
        assertFalse(UpdateDecision.isValidSha256("A".repeat(64)))
        assertFalse(UpdateDecision.isValidSha256("a".repeat(63)))
    }

    @Test
    fun `newer compares versions`() {
        assertTrue(UpdateDecision.newer("3.6.31", "3.6.30"))
        assertFalse(UpdateDecision.newer("3.6.30", "3.6.30"))
        assertTrue(UpdateDecision.newer("v3.7.0", "3.6.30"))
    }

    private fun tempFile(name: String): File {
        val dir = Files.createTempDirectory("classmemo-update").toFile()
        dir.deleteOnExit()
        return File(dir, name).apply { deleteOnExit() }
    }
}
