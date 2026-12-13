package com.rnmd.tgu.dpi

import org.junit.Assert.*
import org.junit.Test

class AdaptivePolicyTest {
    @Test fun stableStartsAtFourBytesAndOnlyRotatesOnFailure() {
        val p = AdaptivePolicy(stableMicro = true)
        val t = p.choose("rr1.googlevideo.com")!!
        assertEquals(316, t.mode)
        repeat(20) { assertEquals(316, p.choose("rr2.googlevideo.com")!!.mode) }
        assertEquals(104, p.choose("discord.com")!!.mode)
        assertFalse(p.preferMediaFromProbe(315))
        p.failure(t); assertEquals(316, p.choose("rr1.googlevideo.com")!!.mode)
        p.failure(t); assertEquals(315, p.choose("rr1.googlevideo.com")!!.mode)
        for (expected in listOf(317, 318, 316)) {
            val current = p.choose("rr1.googlevideo.com")!!
            p.failure(current); p.failure(current)
            assertEquals(expected, p.choose("rr1.googlevideo.com")!!.mode)
        }
        val discord = p.choose("discord.com")!!
        repeat(5) { p.failure(discord) }
        assertEquals(104, p.choose("discord.com")!!.mode)
    }
    @Test fun startsWithCombinedAndIsolatesServiceGroups() {
        val p = AdaptivePolicy()
        val discord = p.choose("gateway.discord.gg")!!
        assertEquals(104, discord.mode)
        repeat(3) { p.choose("rr1.googlevideo.com") }
        assertEquals(105, p.choose("rr2.googlevideo.com")!!.mode)
        assertEquals(104, p.choose("discord.com")!!.mode)
        assertNull(p.choose("evil-discord.com"))
        assertNull(p.choose(null))
    }
    @Test fun remembersMediaOnlyOnStrongEvidenceAndIgnoresStaleFailures() {
        val saved = mutableMapOf<String, Int>()
        val p = AdaptivePolicy(persist = { g, m -> saved[g] = m })
        val first = p.choose("rr1.googlevideo.com")!!
        assertEquals(262144L, first.threshold)
        p.choose("rr1.googlevideo.com"); p.choose("rr1.googlevideo.com")
        val second = p.choose("rr1.googlevideo.com")!!
        repeat(3) { p.failure(first) }
        p.success(second)
        assertEquals(105, saved["media"])
        repeat(10) { assertEquals(105, p.choose("rr1.googlevideo.com")!!.mode) }
    }
    @Test fun delayedStrongMediaEvidenceCanWinUntilAnotherModeIsConfirmed() {
        val saved = mutableMapOf<String, Int>()
        val p = AdaptivePolicy(persist = { g, m -> saved[g] = m })
        val first = p.choose("rr1.googlevideo.com")!!
        repeat(2) { p.choose("rr1.googlevideo.com") }
        val next = p.choose("rr2.googlevideo.com")!!
        assertEquals(105, next.mode)
        p.success(first)
        assertEquals(104, saved["media"])
        p.success(next)
        assertEquals(104, p.choose("rr3.googlevideo.com")!!.mode)
    }
    @Test fun mediaTlsCanBeInitialPreferenceWithoutConfirmation() {
        val p = AdaptivePolicy(initialMediaMode = 106)
        assertEquals(106, p.choose("rr1.googlevideo.com")!!.mode)
        assertEquals(104, p.choose("discord.com")!!.mode)
        assertFalse(p.summary().contains("✓"))
    }
    @Test fun provisionalProbeHintDoesNotPersistAndAllowsEightTrials() {
        val saved = mutableMapOf<String, Int>()
        val p = AdaptivePolicy(persist = { g, m -> saved[g] = m })
        assertTrue(p.preferMediaFromProbe(106))
        repeat(8) { assertEquals(106, p.choose("rr1.googlevideo.com")!!.mode) }
        assertTrue(saved.isEmpty())
        assertNotEquals(106, p.choose("rr1.googlevideo.com")!!.mode)
    }
    @Test fun confirmedMediaWinnerIsNotOverriddenByTlsOnlyProbe() {
        val p = AdaptivePolicy()
        p.success(p.choose("rr1.googlevideo.com")!!)
        assertFalse(p.preferMediaFromProbe(106))
        assertEquals(104, p.choose("rr2.googlevideo.com")!!.mode)
    }
    @Test fun rotatesAfterTwoFailuresAndRestoresSavedMode() {
        val p = AdaptivePolicy(restore = { if (it == "discord") 103 else null })
        val t = p.choose("discord.com")!!
        assertEquals(103, t.mode)
        p.failure(t)
        assertEquals(103, p.choose("discord.com")!!.mode)
        p.failure(t)
        assertEquals(101, p.choose("discord.com")!!.mode)
    }
}
