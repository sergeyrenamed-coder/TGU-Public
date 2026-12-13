package com.rnmd.tgu.dpi

import java.io.DataInputStream
import java.io.OutputStream

/** Split only the first complete TLS ClientHello record. No TLS termination. */
internal object TlsRecordSplit {
    fun fragment(record: ByteArray, offset: Int): List<ByteArray> {
        if (record.size < 7 || record[0].toInt() != 22 ||
            record[1].toInt() != 3 || record[5].toInt() != 1) return listOf(record)
        val len = ((record[3].toInt() and 255) shl 8) or (record[4].toInt() and 255)
        if (len != record.size - 5 || len > 16384 || offset !in 1 until len) return listOf(record)
        fun part(start: Int, end: Int): ByteArray {
            val n = end - start
            return byteArrayOf(record[0], record[1], record[2], (n shr 8).toByte(), n.toByte()) +
                record.copyOfRange(5 + start, 5 + end)
        }
        return listOf(part(0, offset), part(offset, len))
    }

    // Offset of the hostname within a complete ClientHello record, or null.
    // The parser intentionally does not rewrite SNI or decrypt TLS.
    fun sniOffset(record: ByteArray): Int? {
        fun u8(p: Int) = record[p].toInt() and 255
        fun u16(p: Int) = (u8(p) shl 8) or u8(p + 1)
        if (record.size < 44 || u8(0) != 22 || u8(1) != 3 || u8(5) != 1) return null
        if (u16(3) != record.size - 5) return null
        val end = 9 + ((u8(6) shl 16) or (u8(7) shl 8) or u8(8))
        if (end > record.size || end < 44) return null
        var p = 43
        p += 1 + u8(p)
        if (p + 2 > end) return null
        p += 2 + u16(p)
        if (p >= end) return null
        p += 1 + u8(p)
        if (p + 2 > end) return null
        val extensionsEnd = p + 2 + u16(p)
        p += 2
        if (extensionsEnd > end) return null
        while (p + 4 <= extensionsEnd) {
            val type = u16(p)
            val next = p + 4 + u16(p + 2)
            p += 4
            if (next > extensionsEnd) return null
            if (type == 0) {
                if (p + 2 > next) return null
                val namesEnd = p + 2 + u16(p)
                p += 2
                if (namesEnd > next) return null
                while (p + 3 <= namesEnd) {
                    val nameType = u8(p)
                    val size = u16(p + 1)
                    p += 3
                    if (p + size > namesEnd) return null
                    if (nameType == 0 && size >= 2) return p
                    p += size
                }
                return null
            }
            p = next
        }
        return null
    }

    fun hostname(record: ByteArray): String? {
        val p = sniOffset(record) ?: return null
        val len = ((record[p - 2].toInt() and 255) shl 8) or (record[p - 1].toInt() and 255)
        if (p + len > record.size) return null
        return String(record, p, len, Charsets.US_ASCII).lowercase(java.util.Locale.ROOT)
    }

    fun isMediaHost(host: String?): Boolean =
        host == "googlevideo.com" || host?.endsWith(".googlevideo.com") == true

    // Structural metadata only: no key material, identifiers or handshake bytes retained.
    fun extensionSummary(record: ByteArray): String {
        fun u8(p: Int) = record[p].toInt() and 255
        fun u16(p: Int) = (u8(p) shl 8) or u8(p + 1)
        if (record.size < 44 || u8(0) != 22 || u8(1) != 3 || u8(5) != 1 ||
            u16(3) != record.size - 5) return "invalid"
        val end = 9 + ((u8(6) shl 16) or (u8(7) shl 8) or u8(8))
        if (end !in 44..record.size) return "partial"
        var p = 43
        p += 1 + u8(p)
        if (p + 2 > end) return "invalid"
        p += 2 + u16(p)
        if (p >= end) return "invalid"
        p += 1 + u8(p)
        if (p + 2 > end) return "none"
        val extEnd = p + 2 + u16(p)
        p += 2
        if (extEnd > end) return "invalid"
        var keyShare = 0
        var padding = 0
        var alpn = 0
        var groups = 0
        var shares = "—"
        while (p + 4 <= extEnd) {
            val type = u16(p)
            val n = u16(p + 2)
            p += 4
            if (p + n > extEnd) return "invalid"
            when (type) {
                51 -> {
                    keyShare = n
                    val ids = mutableListOf<String>()
                    if (n >= 2 && u16(p) == n - 2) {
                        var q = p + 2
                        while (q + 4 <= p + n && ids.size < 16) {
                            val id = u16(q)
                            val size = u16(q + 2)
                            q += 4
                            if (q + size > p + n) break
                            ids.add("0x%04x".format(java.util.Locale.ROOT, id))
                            q += size
                        }
                        if (q == p + n) shares = ids.joinToString(",")
                    }
                }
                21 -> padding = n
                16 -> alpn = n
                10 -> groups = n
            }
            p += n
        }
        if (p != extEnd) return "invalid"
        return "key_share=$keyShare padding=$padding ALPN=$alpn groups=$groups shares=$shares"
    }

    private val microSizes = mapOf(
        310 to 2, 311 to 4, 312 to 8, 313 to 16, 314 to 32,
        315 to 2, 316 to 4, 317 to 8, 318 to 16, 319 to 32
    )

    fun isMicroMode(mode: Int): Boolean = mode in microSizes
    fun isTlsMicroMode(mode: Int): Boolean = mode in 315..319
    fun microChunkSize(mode: Int): Int? = microSizes[mode]
    fun microLabel(mode: Int): String? = microChunkSize(mode)?.let {
        "${if (isTlsMicroMode(mode)) "TLS" else "TCP"} Micro $it B"
    }

    private fun tcpMicroParts(record: ByteArray, size: Int): List<ByteArray> =
        (record.indices step size).map { start ->
            record.copyOfRange(start, minOf(start + size, record.size))
        }

    private fun tlsMicroParts(record: ByteArray, size: Int): List<ByteArray> {
        val payloadSize = record.size - 5
        return (0 until payloadSize step size).map { start ->
            val end = minOf(start + size, payloadSize)
            val length = end - start
            byteArrayOf(record[0], record[1], record[2], (length shr 8).toByte(), length.toByte()) +
                record.copyOfRange(5 + start, 5 + end)
        }
    }

    private fun mediaPlan(record: ByteArray, mode: Int, sni: Int, host: String): List<ByteArray> {
        val suffix = sni + host.lastIndexOf("googlevideo.com")
        val cuts = listOf(1, sni + 1, suffix + 3, suffix + 8)
            .filter { it in 1 until record.size }.distinct().sorted()
        if (mode == 105) {
            // Preserve TLS wire bytes; split the first write and selected hostname boundaries.
            return (listOf(0) + cuts + record.size).zipWithNext { x, y -> record.copyOfRange(x, y) }
        }
        // Split handshake payload into multiple valid TLS records, preserving every byte.
        val sniCuts = listOf(sni + 1, suffix + 3, suffix + 8)
            .map { it - 5 }.filter { it in 1 until record.size - 5 }
        val payloadCuts = (sniCuts + if (mode == 303)
            (384 until record.size - 5 step 384).toList() else emptyList()).distinct().sorted()
        val parts = (listOf(0) + payloadCuts + (record.size - 5)).zipWithNext { x, y ->
            val n = y - x
            byteArrayOf(record[0], record[1], record[2], (n shr 8).toByte(), n.toByte()) +
                record.copyOfRange(5 + x, 5 + y)
        }
        return parts.flatMapIndexed { i, part ->
            if (i == 0) listOf(part.copyOfRange(0, 1), part.copyOfRange(1, part.size)) else listOf(part)
        }
    }

    // 0=control; 1/2/8=legacy TLS record offsets;
    // 101-107=existing TCP/TLS experiments; 301-303=native and long-hello labs;
    // 310-314=TCP micro-writes; 315-319=TLS-record micro-fragments.

    fun plan(record: ByteArray, mode: Int): List<ByteArray> {
        if (record.size < 7 || record[0].toInt() != 22 ||
            record[1].toInt() != 3 || record[5].toInt() != 1) return listOf(record)
        if (isMicroMode(mode)) {
            val host = hostname(record)
            val size = microChunkSize(mode) ?: return listOf(record)
            if (!isMediaHost(host)) return plan(record, 104)
            return if (isTlsMicroMode(mode)) tlsMicroParts(record, size) else tcpMicroParts(record, size)
        }
        if (mode == 301) return listOf(record)
        if (mode == 107 || mode == 302) return plan(record, 106)
        if (mode in 105..106 || mode == 303) {
            val host = hostname(record)
            val sni = sniOffset(record)
            if (sni != null && host != null && isMediaHost(host)) return mediaPlan(record, mode, sni, host)
            return plan(record, 104)
        }
        val sni = if (mode in 102..104) sniOffset(record) else null
        val boundary = sni?.plus(1)
        return when (mode) {
            101 -> listOf(record.copyOfRange(0, 1), record.copyOfRange(1, record.size))
            102 -> if (boundary != null) listOf(record.copyOfRange(0, boundary), record.copyOfRange(boundary, record.size)) else listOf(record)
            103 -> if (boundary != null) fragment(record, boundary - 5) else listOf(record)
            104 -> if (boundary != null) fragment(record, boundary - 5).flatMapIndexed { i, part ->
                if (i == 0 && part.size > 1) listOf(part.copyOfRange(0, 1), part.copyOfRange(1, part.size)) else listOf(part)
            } else listOf(record)
            else -> fragment(record, mode)
        }
    }

    /** Preserve non-TLS traffic and partial EOF without changing payload. */
    fun sendFirst(input: DataInputStream, out: OutputStream, offset: Int, onHello: (String?) -> Unit = {}, onRecord: (String?, Int) -> Unit = { _, _ -> }, onExtensions: (String?, String) -> Unit = { _, _ -> }, onMicro: (Int, Int) -> Unit = { _, _ -> }, selectMode: ((String?) -> Int)? = null, onSplit: () -> Unit) {
        val first = input.read()
        if (first < 0) return
        if (first != 22 || offset == 0) { out.write(first); out.flush(); return }
        val header = byteArrayOf(first.toByte(), 0, 0, 0, 0)
        var filled = 1
        while (filled < 5) {
            val n = input.read(header, filled, 5 - filled)
            if (n < 0) { out.write(header, 0, filled); out.flush(); return }
            filled += n
        }
        val len = ((header[3].toInt() and 255) shl 8) or (header[4].toInt() and 255)
        if (header[1].toInt() != 3 || len !in 2..16384) { out.write(header); out.flush(); return }
        val record = ByteArray(5 + len)
        header.copyInto(record)
        filled = 5
        while (filled < record.size) {
            val n = input.read(record, filled, record.size - filled)
            if (n < 0) { out.write(record, 0, filled); out.flush(); return }
            filled += n
        }
        val host = hostname(record)
        onRecord(host, record.size)
        if (isMediaHost(host)) onExtensions(host, extensionSummary(record))
        onHello(host)
        val mode = selectMode?.invoke(host) ?: offset
        val parts = plan(record, mode)
        if (isMicroMode(mode) && isMediaHost(host)) onMicro(mode, parts.size)
        for ((i, part) in parts.withIndex()) {
            if (i > 0 && mode in listOf(101, 102, 104, 105, 106, 107, 302, 303)) Thread.sleep(20)
            out.write(part); out.flush()
        }
        if (parts.size > 1) onSplit()
    }
}
