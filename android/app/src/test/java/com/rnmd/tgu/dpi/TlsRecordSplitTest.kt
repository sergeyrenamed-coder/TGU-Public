package com.rnmd.tgu.dpi

import org.junit.Assert.*
import org.junit.Test

class TlsRecordSplitTest {
    private fun hello(host: String = "example.com"): ByteArray {
        val name = host.toByteArray()
        val sni = byteArrayOf(0, (name.size + 3).toByte(), 0, 0, name.size.toByte()) + name
        val ext = byteArrayOf(0, 0, 0, sni.size.toByte()) + sni
        val body = byteArrayOf(3, 3) + ByteArray(32) + byteArrayOf(0, 0, 2, 0x13, 1, 1, 0, 0, ext.size.toByte()) + ext
        val handshake = byteArrayOf(1, 0, 0, body.size.toByte()) + body
        return byteArrayOf(22, 3, 1, 0, handshake.size.toByte()) + handshake
    }
    private fun largeHello(): ByteArray {
        val record = hello("rr1---sn-test.googlevideo.com")
        val n = 1400
        val extension = byteArrayOf(0, 51, (n shr 8).toByte(), n.toByte()) + ByteArray(n)
        val extended = record + extension
        fun put16(p: Int, v: Int) {
            extended[p] = (v shr 8).toByte()
            extended[p + 1] = v.toByte()
        }
        put16(3, extended.size - 5)
        val bodySize = extended.size - 9
        extended[6] = (bodySize shr 16).toByte()
        put16(7, bodySize)
        // Synthetic fixture: session ID length=0, one cipher, one compression method.
        put16(50, extended.size - 52)
        return extended
    }
    @Test fun extractsOnlyKeyShareGroupIdsFromValidVector() {
        val record = largeHello()
        val p = record.size - 1400
        // One 1394-byte synthetic key share; do not expose its key bytes.
        record[p] = 0x05
        record[p + 1] = 0x76
        record[p + 2] = 0x11
        record[p + 3] = 0xec.toByte()
        record[p + 4] = 0x05
        record[p + 5] = 0x72
        assertTrue(TlsRecordSplit.extensionSummary(record).contains("shares=0x11ec"))
    }
    @Test fun longHelloHasBoundedRecordsAndPreservesHandshake() {
        val record = largeHello()
        assertTrue(TlsRecordSplit.isMediaHost(TlsRecordSplit.hostname(record)))
        assertTrue(TlsRecordSplit.extensionSummary(record).contains("key_share=1400"))
        val wire = TlsRecordSplit.plan(record, 303).fold(ByteArray(0)) { x, y -> x + y }
        val payload = java.io.ByteArrayOutputStream()
        var p = 0
        while (p < wire.size) {
            assertTrue(p + 5 <= wire.size)
            val n = ((wire[p + 3].toInt() and 255) shl 8) or (wire[p + 4].toInt() and 255)
            assertTrue(n in 1..384)
            assertTrue(p + 5 + n <= wire.size)
            payload.write(wire, p + 5, n)
            p += 5 + n
        }
        assertArrayEquals(record.copyOfRange(5, record.size), payload.toByteArray())
    }
    @Test fun tcpMicroProfilesPreserveOriginalWireBytesAndBoundEachWrite() {
        val record = hello("rr1---sn-test.googlevideo.com")
        for (mode in 310..314) {
            val size = requireNotNull(TlsRecordSplit.microChunkSize(mode))
            val parts = TlsRecordSplit.plan(record, mode)
            assertTrue(parts.size > 1)
            assertTrue(parts.all { it.size in 1..size })
            assertArrayEquals(record, parts.fold(ByteArray(0)) { a, b -> a + b })
            assertTrue(TlsRecordSplit.microLabel(mode)?.startsWith("TCP") == true)
        }
    }
    @Test fun tlsMicroProfilesPreserveHandshakeAcrossBoundedRecords() {
        val record = largeHello()
        for (mode in 315..319) {
            val size = requireNotNull(TlsRecordSplit.microChunkSize(mode))
            val parts = TlsRecordSplit.plan(record, mode)
            assertTrue(parts.size > 1)
            val payload = java.io.ByteArrayOutputStream()
            for (part in parts) {
                assertEquals(22, part[0].toInt() and 255)
                assertEquals(record[1].toInt() and 255, part[1].toInt() and 255)
                assertEquals(record[2].toInt() and 255, part[2].toInt() and 255)
                val n = ((part[3].toInt() and 255) shl 8) or (part[4].toInt() and 255)
                assertEquals(part.size - 5, n)
                assertTrue(n in 1..size)
                payload.write(part, 5, n)
            }
            assertArrayEquals(record.copyOfRange(5, record.size), payload.toByteArray())
            assertTrue(TlsRecordSplit.microLabel(mode)?.startsWith("TLS") == true)
        }
    }
    @Test fun microProfilesLeaveNonMediaOnExistingCombinedPlan() {
        val record = hello("discord.com")
        val expected = TlsRecordSplit.plan(record, 104)
        for (mode in 310..319) {
            val actual = TlsRecordSplit.plan(record, mode)
            assertEquals(expected.size, actual.size)
            expected.zip(actual).forEach { (a, b) -> assertArrayEquals(a, b) }
        }
    }
    @Test fun mediaProfilesKeepNonMediaCombinedUnchanged() {
        val record = hello("discord.com")
        for (mode in listOf(105, 106, 303)) {
            val expected = TlsRecordSplit.plan(record, 104)
            val actual = TlsRecordSplit.plan(record, mode)
            assertEquals(expected.size, actual.size)
            expected.zip(actual).forEach { (x, y) -> assertArrayEquals(x, y) }
        }
    }
    @Test fun mediaTcpPreservesWireBytes() {
        val record = hello("rr1---sn-test.googlevideo.com")
        assertTrue(TlsRecordSplit.isMediaHost(TlsRecordSplit.hostname(record)))
        val parts = TlsRecordSplit.plan(record, 105)
        assertTrue(parts.size > 3)
        assertArrayEquals(record, parts.fold(ByteArray(0)) { x, y -> x + y })
        assertFalse(TlsRecordSplit.isMediaHost("notgooglevideo.com"))
    }
    @Test fun mssModeKeepsMediaTlsRecordPlan() {
        val record = hello("rr1---sn-test.googlevideo.com")
        val expected = TlsRecordSplit.plan(record, 106)
        val actual = TlsRecordSplit.plan(record, 107)
        assertEquals(expected.size, actual.size)
        expected.zip(actual).forEach { (x, y) -> assertArrayEquals(x, y) }
    }
    @Test fun mediaTlsPreservesHandshakePayload() {
        val record = hello("rr1---sn-test.googlevideo.com")
        val bytes = TlsRecordSplit.plan(record, 106).fold(ByteArray(0)) { x, y -> x + y }
        var p = 0
        val payload = java.io.ByteArrayOutputStream()
        while (p < bytes.size) {
            val n = ((bytes[p + 3].toInt() and 255) shl 8) or (bytes[p + 4].toInt() and 255)
            payload.write(bytes, p + 5, n)
            p += 5 + n
        }
        assertArrayEquals(record.copyOfRange(5, record.size), payload.toByteArray())
    }
    @Test fun findsSniAndPreservesWireBytesForTcpSplit() {
        val record = hello()
        val offset = requireNotNull(TlsRecordSplit.sniOffset(record))
        assertEquals("example.com", String(record.copyOfRange(offset, offset + 11)))
        val parts = TlsRecordSplit.plan(record, 102)
        assertEquals(2, parts.size)
        assertArrayEquals(record, parts[0] + parts[1])
    }
    @Test fun sniRecordSplitPreservesHandshake() {
        val record = hello()
        val parts = TlsRecordSplit.plan(record, 103)
        assertEquals(2, parts.size)
        assertArrayEquals(record.drop(5).toByteArray(), parts[0].drop(5).toByteArray() + parts[1].drop(5).toByteArray())
    }
    @Test fun truncatedClientHelloDoesNotCrashParser() {
        val record = hello()
        for (i in 0 until record.size) assertNull(TlsRecordSplit.sniOffset(record.copyOf(i)))
    }

    @Test fun preservesClientHelloPayload() {
        val record = byteArrayOf(22, 3, 1, 0, 8, 1, 0, 0, 4, 5, 6, 7, 8)
        val parts = TlsRecordSplit.fragment(record, 2)
        assertEquals(2, parts.size)
        assertEquals(2, parts[0][4].toInt())
        assertEquals(6, parts[1][4].toInt())
        assertArrayEquals(record.copyOfRange(5, record.size), parts[0].drop(5).toByteArray() + parts[1].drop(5).toByteArray())
    }
    @Test fun doesNotModifyOtherRecordsOrMalformedInput() {
        val data = byteArrayOf(23, 3, 3, 0, 2, 1, 2)
        assertArrayEquals(data, TlsRecordSplit.fragment(data, 1).single())
        val malformed = byteArrayOf(22, 3, 1, 0, 9, 1, 2)
        assertArrayEquals(malformed, TlsRecordSplit.fragment(malformed, 1).single())
    }
    @Test fun controlModePassesBytesUnchanged() {
        val data = byteArrayOf(22, 3, 1, 0, 2, 1, 2)
        val input = java.io.DataInputStream(data.inputStream())
        val out = java.io.ByteArrayOutputStream()
        TlsRecordSplit.sendFirst(input, out, 0) { fail("unexpected split") }
        input.copyTo(out)
        assertArrayEquals(data, out.toByteArray())
    }
}
