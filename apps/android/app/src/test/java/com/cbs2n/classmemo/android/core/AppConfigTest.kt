package com.cbs2n.classmemo.android.core

import com.cbs2n.classmemo.android.BuildConfig
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.fail
import org.junit.Test

class AppConfigTest {
    @Test
    fun `empty stored config falls back to the compiled default`() {
        // 站内分发版编译期带了默认地址 → 老用户升级后地址仍然可用；
        // 公开版没有默认地址 → 保持未配置，交给用户手填。
        if (BuildConfig.APP_DEFAULT_BASE.isBlank()) {
            assertNull(AppConfig.fromStored(null))
            assertNull(AppConfig.fromStored(""))
            assertNull(AppConfig.fromStored("   "))
        } else {
            assertEquals(
                BuildConfig.APP_DEFAULT_BASE,
                AppConfig.fromStored(null)?.baseUrl,
            )
        }
        // 存了但不是合法地址，任何时候都不该被采纳
        assertNull(AppConfig.fromStored("not a url"))
    }

    @Test
    fun `runtime server requires https`() {
        val config = AppConfig.create(" https://school.example.com/ ")
        assertEquals("https://school.example.com", config.baseUrl)
        assertEquals("https://school.example.com/", config.homeUrl)
        assertInvalid("http://school.example.com")
    }

    @Test
    fun `runtime server rejects credentials query and fragment`() {
        for (raw in listOf(
            "https://user@school.example.com",
            "https://school.example.com/?next=elsewhere",
            "https://school.example.com/#fragment",
        )) {
            assertInvalid(raw)
        }
    }

    private fun assertInvalid(raw: String) {
        try {
            AppConfig.create(raw)
            fail("应当拒绝地址：$raw")
        } catch (_: IllegalArgumentException) {
            // 预期路径：非法地址不得进入运行时配置。
        }
    }
}