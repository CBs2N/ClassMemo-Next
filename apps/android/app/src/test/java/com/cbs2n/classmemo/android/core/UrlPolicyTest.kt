package com.cbs2n.classmemo.android.core

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UrlPolicyTest {
    private val policy = UrlPolicy("https://school.example.com")

    @Test
    fun `same origin is internal`() {
        assertTrue(policy.isInternal("https://school.example.com/"))
        assertTrue(policy.isInternal("https://school.example.com/memo?date=2026-11-10"))
        assertTrue(policy.isInternal("https://school.example.com:443/messages"))
    }

    @Test
    fun `host suffix attack is external`() {
        assertFalse(policy.isInternal("https://school.example.com.evil.example/"))
        assertFalse(policy.isInternal("https://evil.example/?next=school.example.com"))
    }

    @Test
    fun `https never downgrades to http`() {
        assertFalse(policy.isInternal("http://school.example.com/"))
    }

    @Test
    fun `different port is external`() {
        assertFalse(policy.isInternal("https://school.example.com:8443/"))
    }

    @Test
    fun `non web schemes are not navigable`() {
        assertFalse(policy.isWebUrl("javascript:alert(1)"))
        assertFalse(policy.isInternal("file:///etc/passwd"))
        assertFalse(policy.isInternal("intent://evil"))
    }

    @Test
    fun `explicit dev port must match`() {
        val dev = UrlPolicy("http://192.0.2.2:3000")
        assertTrue(dev.isInternal("http://192.0.2.2:3000/login"))
        assertFalse(dev.isInternal("http://192.0.2.2:3001/login"))
    }
}
