package com.rnmd.tgu.proxy

import org.junit.Assert.*
import org.junit.Test

class DirectOnlyConfigTest {
    @Test fun directOnlyRemovesAllExternalRelayOptionsWithoutMutatingSavedConfig() {
        val profile = ProxyProfile("test", "test", ProxyType.SOCKS5, "example.invalid", 1080)
        val original = ProxyConfig(upstreamProfile = profile, cfProxyEnabled = true,
            cfProxyFirst = true, cfProxyPriority = true, cfDomainRefreshEnabled = true,
            dcRedirects = mapOf(2 to "example.invalid"))
        val direct = original.directOnlyConfig()
        assertNull(direct.upstreamProfile)
        assertFalse(direct.cfProxyEnabled)
        assertFalse(direct.cfProxyFirst)
        assertFalse(direct.cfProxyPriority)
        assertFalse(direct.cfDomainRefreshEnabled)
        assertEquals(MtProtoConstants.DEFAULT_DC_REDIRECTS, direct.dcRedirects)
        assertEquals(RuntimeRouteMode.WS_TCP, direct.runtimeRouteMode())
        assertTrue(direct.getAllCfDomains().isEmpty())
        assertEquals(profile, original.upstreamProfile)
        assertTrue(original.cfProxyEnabled)
        assertEquals(original.secret, direct.secret)
    }
}
