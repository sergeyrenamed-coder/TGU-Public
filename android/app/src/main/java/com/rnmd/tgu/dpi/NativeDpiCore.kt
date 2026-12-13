package com.rnmd.tgu.dpi

import android.os.ParcelFileDescriptor
import java.net.Socket

/** Native operations on a borrowed duplicate of a protected TCP socket. */
internal object NativeDpiCore {
    val available: Boolean = runCatching { System.loadLibrary("rnmd_dpi") }.isSuccess
    private external fun setWindow(fd: Int, bytes: Int): Int
    private external fun snapshot(fd: Int): IntArray

    class Window(private val socket: Socket) {
        @Volatile var applied = false
            private set
        @Volatile var releaseFailed = false
            private set
        private var attemptedRelease = false
        private var error = 0
        private var actual = 0

        @Synchronized fun apply(): Boolean {
            if (!available) { error = -1; return false }
            return try {
                ParcelFileDescriptor.fromSocket(socket).use { fd ->
                    actual = setWindow(fd.fd, 2048)
                    applied = actual > 0
                    if (!applied) error = actual
                }
                applied
            } catch (_: Exception) { error = -1; false }
        }

        // Raising the clamp does not renegotiate the SYN window scale.
        // This is a conservative post-handshake cap, not an exact reset to defaults.
        @Synchronized fun release(): Boolean {
            if (!applied || attemptedRelease) return false
            attemptedRelease = true
            return try {
                ParcelFileDescriptor.fromSocket(socket).use { fd ->
                    val result = setWindow(fd.fd, 65535)
                    if (result <= 0) { error = result; releaseFailed = true; false }
                    else { actual = result; true }
                }
            } catch (_: Exception) { error = -1; releaseFailed = true; false }
        }

        @Synchronized fun describe(): String {
            val prefix = "clamp=$actual, errno=${if (error < 0) -error else 0}"
            if (!available || socket.isClosed) return prefix
            return try {
                val s = ParcelFileDescriptor.fromSocket(socket).use { snapshot(it.fd) }
                if (s.size != 7) prefix else
                    "$prefix · state=${s[0]} rtt=${s[1] / 1000}ms retrans=${s[2]} MSS=${s[3]} rcv_space=${s[4]} rcv_ssthresh=${s[5]} kernel_clamp=${s[6]}"
            } catch (_: Exception) { prefix }
        }
    }
}
