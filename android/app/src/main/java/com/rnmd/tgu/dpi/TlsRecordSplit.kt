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

    // 0=control; 1/2/8=legacy TLS record offsets;
    // 101=TCP write split at byte 1; 102=TCP write split inside SNI;
    // 103=TLS record split inside SNI; 104=combined SNI record and TCP write split.
    fun plan(record: ByteArray, mode: Int): List<ByteArray> {
        if (record.size < 7 || record[0].toInt() != 22 ||
            record[1].toInt() != 3 || record[5].toInt() != 1) return listOf(record)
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
    fun sendFirst(input: DataInputStream, out: OutputStream, offset: Int, onSplit: () -> Unit) {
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
        val parts = plan(record, offset)
        for ((i, part) in parts.withIndex()) {
            if (i > 0 && offset in listOf(101, 102, 104)) Thread.sleep(20)
            out.write(part); out.flush()
        }
        if (parts.size > 1) onSplit()
    }
}
