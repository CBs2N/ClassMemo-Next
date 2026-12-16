package com.cbs2n.classmemo.android.update

import org.junit.Assert.assertEquals
import org.junit.Test

class UpdateRecoveryTest {
    @Test
    fun `only granted permission bypasses the recent completed check on resume`() {
        assertEquals(true, UpdateDecision.shouldThrottle("a", "a", false, 2500L, 1800000L))
        assertEquals(false, UpdateDecision.shouldThrottle("a", "a", true, 2500L, 1800000L))
    }

    @Test
    fun `check from previous server does not delay a new server`() {
        assertEquals(false, UpdateDecision.shouldThrottle("b", "a", false, 2500L, 1800000L))
        assertEquals(false, UpdateDecision.shouldThrottle("b", "b", false, 1800000L, 1800000L))
    }

    @Test
    fun `queued download takes precedence over stale history`() {
        val history = listOf(1L to UpdateDecision.STATUS_FAILED, 2L to UpdateDecision.STATUS_SUCCESSFUL)
        assertEquals(3L, UpdateDecision.targetOwner(history + (3L to UpdateDecision.STATUS_PENDING), false))
        assertEquals(2L, UpdateDecision.targetOwner(history, true))
        assertEquals(null, UpdateDecision.targetOwner(history, false))
        assertEquals(null, UpdateDecision.targetOwner(history.take(1), true))
    }

    @Test
    fun `orphaned record must match current manifest before recovery`() {
        val manifest = UpdateDecision.Manifest("2.0", "https://example.test/downloads/new.apk", "a".repeat(64))
        val record = UpdateDecision.Record(-1L, manifest.version, manifest.url, manifest.sha256)
        assertEquals(UpdateDecision.Action.RECOVER_ORPHANED_DOWNLOAD,
            UpdateDecision.decide(record, manifest, null, null, false))
        assertEquals(UpdateDecision.Action.DISCARD_RECORD_AND_RETRY,
            UpdateDecision.decide(record, manifest.copy(sha256 = "b".repeat(64)), null, null, true))
    }
}
