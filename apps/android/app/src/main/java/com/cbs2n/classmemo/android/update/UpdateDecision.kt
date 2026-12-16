package com.cbs2n.classmemo.android.update

import java.io.File
import java.security.MessageDigest

/**
 * 自动更新的纯逻辑决策层。
 *
 * 这一层刻意不引用任何 Android SDK 类（Context / DownloadManager / Environment），
 * 所以「下载状态 + 记录内容 → 下一步动作」的判定可以直接跑 JVM 单测。
 * UpdateChecker 只负责取系统状态、读写文件和执行动作，判定规则全部收敛到这里。
 */
object UpdateDecision {
    /** 切换站点和安装授权成功都要重新拉取清单；拒绝授权时维持普通节流。 */
    fun shouldThrottle(site: String, lastSite: String?, newlyGranted: Boolean, elapsed: Long, interval: Long): Boolean =
        site == lastSite && !newlyGranted && elapsed in 0L until interval


    // 与 DownloadManager 的状态常量保持一致；这里自带一份，避免单测依赖 android.jar。
    const val STATUS_PENDING = 1
    const val STATUS_RUNNING = 2
    const val STATUS_PAUSED = 4
    const val STATUS_SUCCESSFUL = 8
    const val STATUS_FAILED = 16

    /** 与 DownloadManager.ERROR_FILE_ALREADY_EXISTS 相同：目标路径已经被别的下载占用。 */
    const val ERROR_FILE_ALREADY_EXISTS = 1009

    /** 查询 DownloadManager 本身失败（而不是「查不到这个任务」）。 */
    const val STATUS_QUERY_FAILED = -1000

    /** 优先接管仍在写入的任务，避免把旧的完成记录误当成本次下载。 */
    fun targetOwner(tasks: List<Pair<Long, Int>>, fileExists: Boolean): Long? =
        tasks.firstOrNull { (_, status) ->
            status == STATUS_RUNNING || status == STATUS_PAUSED || status == STATUS_PENDING
        }?.first ?: tasks.firstOrNull { fileExists && it.second == STATUS_SUCCESSFUL }?.first

    /** 下一步动作。各分支互斥，一个下载状态只会落到一个动作上。 */
    enum class Action {
        /** 校验通过 → 拉起安装器。 */
        INSTALL,

        /** 校验不通过 → 删除安装包并清理记录，绝不安装。 */
        DISCARD_FILE_AND_RECORD,

        /** 还在下载（排队/运行/暂停）→ 等完成广播。 */
        WAIT_FOR_DOWNLOAD,

        /** 下载失败 → 清理本记录自己的残留后重新下载。 */
        RETRY_DOWNLOAD,

        /** 失败原因是「目标文件已存在」→ 那条路径上多半有另一个 downloadId，不能删文件，只能接管。 */
        ADOPT_EXISTING_DOWNLOAD,

        /** 记录与最新清单不一致 → 丢弃旧记录重新下载。 */
        DISCARD_RECORD_AND_RETRY,

        /** 记录已失效（DownloadManager 里查不到这个任务）→ 清理记录。 */
        EXPIRE_RECORD,

        /** 残缺记录：已入队但没记住 downloadId → 找回原下载，不要重复入队同一路径。 */
        RECOVER_ORPHANED_DOWNLOAD,

        /** 状态查询失败 → 保持现状，下次再说。 */
        KEEP_STATE,

        /** 没有可用记录 → 全新下载。 */
        START_DOWNLOAD,
    }

    /** 参与决策的下载记录快照。id <= 0 表示「已入队但还没记住 downloadId」的残缺记录。 */
    data class Record(
        val id: Long,
        val version: String,
        val url: String,
        val sha256: String,
    ) {
        /** 是否已经拿到 DownloadManager 的 downloadId。 */
        val hasDownloadId: Boolean get() = id > 0L
    }

    /** 参与决策的清单快照。 */
    data class Manifest(
        val version: String,
        val url: String,
        val sha256: String,
    )

    /**
     * 记录是否仍然对得上最新清单。
     * 对不上意味着服务端换了包，旧记录（包括旧安装包）必须整个丢弃重来。
     */
    fun matchesManifest(record: Record, manifest: Manifest): Boolean =
        record.version == manifest.version &&
            record.url == manifest.url &&
            record.sha256.equals(manifest.sha256, ignoreCase = true)

    /**
     * 「记录 + 清单 + 下载状态」→ 下一步动作。
     *
     * @param status DownloadManager 状态；null = 查不到该任务
     * @param reason 失败原因（只有 FAILED 才有意义）
     * @param sha256Matches 安装包是否通过 SHA-256 校验
     */
    fun decide(
        record: Record,
        manifest: Manifest,
        status: Int?,
        reason: Int?,
        sha256Matches: Boolean,
    ): Action {
        if (!matchesManifest(record, manifest)) return Action.DISCARD_RECORD_AND_RETRY
        // 残缺记录：没有 downloadId 就无法查询状态，更不能直接重新入队同一路径。
        if (!record.hasDownloadId) return Action.RECOVER_ORPHANED_DOWNLOAD
        return decideExisting(status, reason, sha256Matches)
    }

    /**
     * 已有 downloadId 时按下载状态分派。
     * SUCCESSFUL / PENDING / RUNNING / PAUSED / FAILED 各自走各自的路径，互不重叠。
     */
    fun decideExisting(status: Int?, reason: Int?, sha256Matches: Boolean): Action = when (status) {
        STATUS_SUCCESSFUL ->
            if (sha256Matches) Action.INSTALL else Action.DISCARD_FILE_AND_RECORD
        STATUS_PENDING, STATUS_RUNNING, STATUS_PAUSED -> Action.WAIT_FOR_DOWNLOAD
        STATUS_FAILED ->
            if (reason == ERROR_FILE_ALREADY_EXISTS) Action.ADOPT_EXISTING_DOWNLOAD else Action.RETRY_DOWNLOAD
        STATUS_QUERY_FAILED -> Action.KEEP_STATE
        null -> Action.EXPIRE_RECORD
        else -> Action.EXPIRE_RECORD
    }

    /**
     * 【P2-8 关键不变式】能不能删除目标安装包。
     *
     * 只有能确认「这个文件属于当前记录」时才允许删除：
     *  - 当前记录连 downloadId 都没有（残缺记录）→ 归属不明，不删；
     *  - 失败原因是 ERROR_FILE_ALREADY_EXISTS → 文件属于另一个下载任务，不删；
     *  - DownloadManager 里还有别的任务在写同一条路径 → 不删。
     *
     * 其余情况（自己这次下载失败留下的半成品）才允许删除。
     */
    fun canDeleteTargetFile(
        hasDownloadId: Boolean,
        failureReason: Int?,
        otherDownloadOnSamePath: Boolean,
    ): Boolean {
        if (!hasDownloadId) return false
        if (failureReason == ERROR_FILE_ALREADY_EXISTS) return false
        if (otherDownloadOnSamePath) return false
        return true
    }

    /**
     * 按上面的不变式删除安装包；返回是否真的删掉了。
     */
    fun discardTargetFile(
        file: File,
        hasDownloadId: Boolean,
        failureReason: Int?,
        otherDownloadOnSamePath: Boolean,
    ): Boolean {
        if (!canDeleteTargetFile(hasDownloadId, failureReason, otherDownloadOnSamePath)) return false
        if (!file.exists()) return true
        return file.delete()
    }

    /** 期望的 SHA-256 必须是 64 位小写十六进制。 */
    fun isValidSha256(value: String): Boolean =
        value.length == 64 && value.all { it in '0'..'9' || it in 'a'..'f' }

    /** 版本号只允许字母数字与 . _ -，且不含 ".."。 */
    fun isSafeVersion(version: String): Boolean =
        version.isNotEmpty() && version.length <= 64 &&
            version.all { it.isLetterOrDigit() || it == '.' || it == '_' || it == '-' } &&
            !version.contains("..")

    /** 计算内容的 SHA-256 十六进制小写摘要。 */
    fun sha256Hex(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256")
        return digest.digest(bytes).joinToString("") { "%02x".format(it.toInt() and 0xff) }
    }

    /**
     * 校验文件的 SHA-256；期望值非法、文件缺失或读取异常一律判为不匹配。
     */
    fun sha256Matches(file: File, expected: String): Boolean {
        if (!isValidSha256(expected) || !file.isFile) return false
        return try {
            file.inputStream().use { input ->
                val digest = MessageDigest.getInstance("SHA-256")
                val buf = ByteArray(64 * 1024)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0) break
                    if (n > 0) digest.update(buf, 0, n)
                }
                val actual = digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
                MessageDigest.isEqual(actual.toByteArray(), expected.toByteArray())
            }
        } catch (_: Exception) {
            false
        }
    }

    /** 3.6.22 > 3.6.21；支持 v 前缀与不同段数。 */
    fun newer(latest: String, current: String): Boolean {
        val a = latest.trim().trimStart('v', 'V').split('.').map { it.toIntOrNull() ?: 0 }
        val b = current.trim().trimStart('v', 'V').split('.').map { it.toIntOrNull() ?: 0 }
        for (i in 0 until maxOf(a.size, b.size)) {
            val av = a.getOrElse(i) { 0 }
            val bv = b.getOrElse(i) { 0 }
            if (av != bv) return av > bv
        }
        return false
    }
}
