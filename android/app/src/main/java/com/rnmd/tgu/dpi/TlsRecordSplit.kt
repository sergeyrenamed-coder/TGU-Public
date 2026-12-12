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
        val parts = fragment(record, offset)
        for (part in parts) { out.write(part); out.flush() }
        if (parts.size == 2) onSplit()
    }
}
