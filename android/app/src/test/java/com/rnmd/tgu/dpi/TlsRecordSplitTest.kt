package com.rnmd.tgu.dpi

import org.junit.Assert.*
import org.junit.Test

class TlsRecordSplitTest {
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
