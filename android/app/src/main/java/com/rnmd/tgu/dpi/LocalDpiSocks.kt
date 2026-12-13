package com.rnmd.tgu.dpi

import android.net.VpnService
import android.net.Network
import java.util.concurrent.atomic.AtomicReference
import java.io.*
import java.net.*
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicLong

/** Authenticated loopback SOCKS5. Every outbound socket is protected from the local VPN. */
internal class LocalDpiSocks(
    private val vpn: VpnService, private val network: Network,
    private val splitOffset: Int, private val suppressQuic: Boolean,
    private val adaptive: AdaptivePolicy? = null
) : Closeable {
    private val loop = InetAddress.getByName("127.0.0.1")
    private val server = ServerSocket(0, 64, loop)
    private val workers = Executors.newCachedThreadPool()
    private val sockets = ConcurrentHashMap.newKeySet<Closeable>()
    private val slots = Semaphore(96)
    @Volatile private var closed = false
    val port = server.localPort
    val user = "tgu"
    val password = ByteArray(24).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it.toInt() and 255) }
    val tcpCount = AtomicLong()
    val mssApplied = AtomicLong()
    val mssRejected = AtomicLong()
    val nativeApplied = AtomicLong()
    val nativeRejected = AtomicLong()
    val nativeReleased = AtomicLong()
    val nativeReleaseErrors = AtomicLong()
    val nativeLast = AtomicReference("—")
    private fun nativeMode(mode: Int) = mode == 301 || mode == 302
    val splits = AtomicLong()
    val mediaSessions = AtomicLong()
    val mediaResponded = AtomicLong()
    val mediaDown = AtomicLong()
    val mediaNoResponse = AtomicLong()
    val adaptiveTimeouts = AtomicLong()
    val mediaStalls = AtomicLong()
    val mediaStrong = AtomicLong()
    val mediaShort = AtomicLong()
    val mediaHandshakeTimeouts = AtomicLong()
    val mediaHelloBytes = AtomicLong()
    val probeHelloBytes = AtomicLong()
    val appExtensions = AtomicReference("—")
    val probeExtensions = AtomicReference("—")
    val microConnections = AtomicLong()
    val microParts = AtomicLong()
    val microLast = AtomicReference("—")
    val mediaServerHandshake = AtomicLong()
    val mediaServerAlert = AtomicLong()
    val mediaServerOther = AtomicLong()
    val diagnosticAttempts = AtomicLong()
    val diagnosticConnected = AtomicLong()
    val diagnosticFailures = AtomicLong()
    val tlsUnknown = AtomicLong()
    val udp443Up = AtomicLong()
    val udp443Down = AtomicLong()
    fun adaptiveSummary(): String = adaptive?.summary() ?: "Ручной режим"
    val udpCount = AtomicLong()
    val errors = AtomicLong()
    val tcpAttempts = AtomicLong()
    val tcpFailures = AtomicLong()
    val tcpUp = AtomicLong()
    val tcpDown = AtomicLong()
    val udpReplies = AtomicLong()
    val dnsSent = AtomicLong()
    val dnsReplies = AtomicLong()
    val quicDropped = AtomicLong()
    val protocolErrors = AtomicLong()
    val udpErrors = AtomicLong()
    val lastError = AtomicReference("—")
    val probe = AtomicReference("Ожидание контрольной проверки")
    val mediaProbe = AtomicReference("Ожидание первого GoogleVideo ClientHello")
    private val probeModes = ConcurrentHashMap<Int, Int>()
    private val mediaProbeStarted = java.util.concurrent.atomic.AtomicBoolean(false)

    private fun recordError(stage: String, e: Exception) {
        if (closed) return
        errors.incrementAndGet()
        val kind = when (e) {
            is SocketTimeoutException -> "timeout"
            is UnknownHostException -> "DNS"
            is NoRouteToHostException -> "no route"
            is ConnectException -> "connect refused/unreachable"
            is EOFException -> "EOF"
            else -> e.javaClass.simpleName
        }
        lastError.set("$stage: $kind · ${e.message.orEmpty().take(180)}")
    }

    private fun copyCounted(input: InputStream, output: OutputStream, counter: AtomicLong, onBytes: (Int) -> Unit = {}) {
        val buffer = ByteArray(16384)
        while (true) {
            val n = input.read(buffer)
            if (n < 0) return
            output.write(buffer, 0, n)
            counter.addAndGet(n.toLong())
            onBytes(n)
        }
    }

    // Linux UAPI TCP_MAXSEG is 2. Use the Android public socket API and a
    // duplicated fd (API 29+), without root, raw packets or reflection.
    private fun configureExperimentalMss(socket: Socket): Boolean {
        return try {
            android.os.ParcelFileDescriptor.fromSocket(socket).use { fd ->
                android.system.Os.setsockoptInt(fd.fileDescriptor, android.system.OsConstants.IPPROTO_TCP, 2, 512)
            }
            mssApplied.incrementAndGet()
            true
        } catch (e: Exception) {
            mssRejected.incrementAndGet()
            lastError.set("TCP_MAXSEG: ${e.javaClass.simpleName}")
            false
        }
    }

    private fun protectedTcp(): Socket {
        val socket = track(Socket())
        try {
            // Android Socket() can defer allocation of the native descriptor.
            // Set a socket option first, before VpnService.protect accesses the fd.
            try { socket.tcpNoDelay = true }
            catch (e: Exception) { throw IOException("TCP fd init: ${e.javaClass.simpleName}", e) }
            if (!vpn.protect(socket)) throw IOException("protect failed (initialized TCP fd)")
            try { network.bindSocket(socket) }
            catch (e: Exception) { throw IOException("Network.bindSocket: ${e.message ?: e.javaClass.simpleName}", e) }
            return socket
        } catch (e: Exception) { release(socket); throw e }
    }

    private fun probeHttp(host: String, address: InetAddress, mode: Int?, tlsOnly: Boolean,
        modern: Boolean = false, offerAlpn: Boolean = false): String {
        var raw: Socket? = null
        var probePort: Int? = null
        var stage = "TCP"
        try {
            raw = if (mode != null) track(Socket()) else protectedTcp()
            raw.soTimeout = 6500
            if (mode != null) {
                raw.bind(InetSocketAddress(loop, 0))
                probePort = raw.localPort
                probeModes[probePort] = mode
                raw.connect(InetSocketAddress(loop, port), 3000)
                val input = DataInputStream(raw.getInputStream())
                val output = DataOutputStream(raw.getOutputStream())
                output.write(byteArrayOf(5, 1, 2)); output.flush()
                check(input.readUnsignedByte() == 5 && input.readUnsignedByte() == 2)
                val u = user.toByteArray(); val p = password.toByteArray()
                output.writeByte(1); output.writeByte(u.size); output.write(u)
                output.writeByte(p.size); output.write(p); output.flush()
                check(input.readUnsignedByte() == 1 && input.readUnsignedByte() == 0)
                val ip = address.address
                output.write(byteArrayOf(5, 1, 0, if (ip.size == 4) 1 else 4))
                output.write(ip); output.writeShort(443); output.flush()
                check(input.readUnsignedByte() == 5)
                check(input.readUnsignedByte() == 0) { "SOCKS connect failed" }
                input.readUnsignedByte()
                when (input.readUnsignedByte()) {
                    1 -> input.bytes(4)
                    4 -> input.bytes(16)
                    3 -> input.bytes(input.readUnsignedByte())
                    else -> error("SOCKS reply")
                }
                input.readUnsignedShort()
            } else raw.connect(InetSocketAddress(address, 443), 6500)
            stage = "TLS"
            val factory = if (modern) {
                stage = "Provider"
                val provider = org.conscrypt.Conscrypt.newProvider()
                val context = javax.net.ssl.SSLContext.getInstance("TLS", provider)
                val trust = javax.net.ssl.TrustManagerFactory.getInstance(javax.net.ssl.TrustManagerFactory.getDefaultAlgorithm())
                trust.init(null as java.security.KeyStore?)
                context.init(null, trust.trustManagers, null)
                stage = "TLS"
                context.socketFactory
            } else javax.net.ssl.SSLSocketFactory.getDefault() as javax.net.ssl.SSLSocketFactory
            val tls = factory.createSocket(raw, host, 443, true) as javax.net.ssl.SSLSocket
            tls.use {
                val params = it.sslParameters
                params.endpointIdentificationAlgorithm = "HTTPS"
                if (offerAlpn) params.applicationProtocols = arrayOf("h2", "http/1.1")
                it.sslParameters = params
                if (modern && offerAlpn) org.conscrypt.Conscrypt.setApplicationProtocols(it, arrayOf("h2", "http/1.1"))
                val started = System.nanoTime()
                it.startHandshake()
                if (tlsOnly) {
                    val alpn = if (offerAlpn) {
                        if (modern) org.conscrypt.Conscrypt.getApplicationProtocol(it) else it.applicationProtocol
                    } else null
                    return "TLS OK ${(System.nanoTime() - started) / 1_000_000} ms" +
                        if (offerAlpn) " · ALPN=${alpn ?: "none"}" else ""
                }
                stage = "HTTP"
                it.outputStream.write("GET / HTTP/1.1\r\nHost: $host\r\nConnection: close\r\n\r\n".toByteArray(Charsets.US_ASCII))
                it.outputStream.flush()
                val line = it.inputStream.bufferedReader(Charsets.US_ASCII).readLine().orEmpty()
                return if (line.startsWith("HTTP/")) line.split(" ").take(2).joinToString(" ") else "нет HTTP"
            }
        } catch (e: Exception) { return "$stage: ${e.javaClass.simpleName}" }
        catch (e: LinkageError) { return "Provider: ${e.javaClass.simpleName}" }
        finally {
            probePort?.let { probeModes.remove(it) }
            raw?.let { release(it) }
        }
    }

    fun runProbe() {
        workers.execute {
            val results = linkedMapOf<String, String>()
            for (host in listOf("example.com", "www.youtube.com", "discord.com")) {
                if (closed) break
                val address = try {
                    val all = network.getAllByName(host)
                    all.firstOrNull { it is Inet4Address } ?: all.first()
                } catch (_: Exception) {
                    results[host] = "DNS failed"
                    probe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" })
                    continue
                }
                val mode = if (splitOffset == 320 || splitOffset == 200 || nativeMode(splitOffset) || splitOffset == 303 || TlsRecordSplit.isMicroMode(splitOffset)) { if (host == "example.com") 0 else 104 } else splitOffset
                results[host] = "${probeHttp(host, address, null, false)} / проверка…"
                probe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" })
                if (closed) break
                results[host] = results.getValue(host).substringBefore(" / ") + " / " + probeHttp(host, address, mode, false)
                probe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" })
            }
        }
    }

    // One bounded comparison per VPN session, using the exact IP seen in real traffic.
    // These are independent, certificate-validated TLS handshakes, never video request replay.
    private fun startMediaProbe(host: String, address: InetAddress) {
        if (closed || !mediaProbeStarted.compareAndSet(false, true)) return
        workers.execute {
            val results = linkedMapOf<String, String>()
            val modes = if (splitOffset == 320) listOf("Direct" to null, "TLS Micro 4 B" to 316)
            else if (TlsRecordSplit.isMicroMode(splitOffset)) listOf("Direct" to null,
                "Media TLS" to 106, "Long ClientHello" to 303,
                (TlsRecordSplit.microLabel(splitOffset) ?: "Micro") to splitOffset)
            else if (splitOffset == 303) listOf("Direct" to null, "Media TLS" to 106,
                "Long ClientHello" to 303)
            else if (nativeMode(splitOffset)) listOf("Direct" to null, "Media TLS" to 106,
                "Native window" to 301, "Native window + TLS" to 302)
            else listOf("Media TLS + MSS 512" to 107, "Media TLS" to 106, "Direct" to null, "Combined" to 104,
                "Media TCP" to 105, "TCP SNI" to 102, "TLS SNI" to 103, "TCP 1" to 101)
            var hintApplied = false
            for ((label, mode) in modes) {
                if (closed) break
                mediaProbe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" } + "\n$label: проверка…")
                val first = probeHttp(host, address, mode, true)
                results[label] = first
                if (!closed && splitOffset != 320 && !hintApplied && adaptive != null && mode != null && mode != 107 && first.startsWith("TLS OK")) {
                    mediaProbe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" } + "\n$label: повторная проверка…")
                    val second = probeHttp(host, address, mode, true)
                    results[label] = "$first / $second"
                    if (!closed && second.startsWith("TLS OK")) {
                        hintApplied = adaptive.preferMediaFromProbe(mode)
                        if (hintApplied) results[label] = "$first / $second · временный приоритет"
                    }
                }
                mediaProbe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" })
            }
            if (splitOffset == 303) {
                // Both providers offer the same ALPN list. Measure what was actually sent,
                // rather than assuming a provider's default includes a hybrid share.
                for ((label, modern, mode) in listOf(
                    Triple("System + ALPN / Media TLS", false, 106),
                    Triple("Modern + ALPN / Media TLS", true, 106),
                    Triple("Modern + ALPN / Long Hello", true, 303)
                )) {
                    if (closed) break
                    probeHelloBytes.set(0)
                    probeExtensions.set("—")
                    mediaProbe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" } + "\n$label: проверка…")
                    val outcome = probeHttp(host, address, mode, true, modern, true)
                    results[label] = "$outcome · ${probeHelloBytes.get()} B · ${probeExtensions.get()}"
                    mediaProbe.set(results.entries.joinToString("\n") { "${it.key}: ${it.value}" })
                }
            }
        }
    }

    fun start() {
        workers.execute {
            while (!closed) {
                val client = try { server.accept() } catch (_: IOException) { break }
                if (!slots.tryAcquire()) { client.close(); continue }
                try { track(client); workers.execute {
                    try { handle(client) } catch (e: Exception) {
                        if (e !is EOFException && e !is SocketException) {
                            protocolErrors.incrementAndGet(); recordError("SOCKS", e)
                        }
                    }
                    finally { release(client); slots.release() }
                } } catch (_: Exception) { release(client); slots.release() }
            }
        }
    }

    private fun <T : Closeable> track(socket: T): T {
        sockets.add(socket)
        if (closed) { release(socket); throw IOException("DPI stopped") }
        return socket
    }
    private fun release(socket: Closeable) { sockets.remove(socket); runCatching { socket.close() } }
    private fun DataInputStream.bytes(n: Int) = ByteArray(n).also { readFully(it) }
    private fun DataInputStream.address(): InetAddress = when (readUnsignedByte()) {
        1 -> InetAddress.getByAddress(bytes(4))
        4 -> InetAddress.getByAddress(bytes(16))
        3 -> network.getAllByName(String(bytes(readUnsignedByte()), Charsets.US_ASCII)).let { addresses ->
            addresses.firstOrNull { it is Inet4Address } ?: addresses.first()
        }
        else -> throw IOException("Unsupported SOCKS address")
    }
    private fun reply(out: DataOutputStream, code: Int, address: InetAddress = loop, port: Int = 0) {
        val raw = address.address
        out.write(byteArrayOf(5, code.toByte(), 0, if (raw.size == 4) 1 else 4))
        out.write(raw); out.writeShort(port); out.flush()
    }

    private fun handle(client: Socket) {
        client.soTimeout = 10000
        val input = DataInputStream(BufferedInputStream(client.getInputStream()))
        val out = DataOutputStream(client.getOutputStream())
        if (input.readUnsignedByte() != 5) return
        val methods = input.bytes(input.readUnsignedByte())
        if (2.toByte() !in methods) { out.write(byteArrayOf(5, -1)); return }
        out.write(byteArrayOf(5, 2)); out.flush()
        if (input.readUnsignedByte() != 1) return
        val name = String(input.bytes(input.readUnsignedByte()), Charsets.UTF_8)
        val pass = String(input.bytes(input.readUnsignedByte()), Charsets.UTF_8)
        val ok = name == user && java.security.MessageDigest.isEqual(pass.toByteArray(), password.toByteArray())
        out.write(byteArrayOf(1, if (ok) 0 else 1)); out.flush()
        if (!ok || input.readUnsignedByte() != 5) return
        val cmd = input.readUnsignedByte()
        if (input.readUnsignedByte() != 0) return
        val address = input.address()
        val port = input.readUnsignedShort()
        client.soTimeout = 0
        when (cmd) {
            1 -> connect(client, input, out, address, port, probeModes.remove(client.port))
            3 -> udp(input, out)
            else -> reply(out, 7)
        }
    }

    private fun connect(client: Socket, input: DataInputStream, out: DataOutputStream, address: InetAddress, port: Int, diagnosticMode: Int?) {
        val diagnostic = diagnosticMode != null
        val attempts = if (diagnostic) diagnosticAttempts else tcpAttempts
        val failures = if (diagnostic) diagnosticFailures else tcpFailures
        attempts.incrementAndGet()
        val family = if (address is Inet4Address) "IPv4" else "IPv6"
        val remote = try { protectedTcp() } catch (e: Exception) {
            failures.incrementAndGet()
            if (!diagnostic) recordError("TCP bind $family", e)
            reply(out, 1); return
        }
        val effectiveMode = diagnosticMode ?: splitOffset
        val window = if (port == 443 && nativeMode(effectiveMode)) NativeDpiCore.Window(remote) else null
        fun releaseWindow() {
            if (window == null) return
            when (window.release()) {
                1 -> { nativeReleased.incrementAndGet(); nativeLast.set(window.describe()) }
                -1 -> { nativeReleaseErrors.incrementAndGet(); nativeLast.set(window.describe()) }
            }
        }
        try {
            client.tcpNoDelay = true
            if (window != null) {
                if (window.apply()) nativeApplied.incrementAndGet()
                else nativeRejected.incrementAndGet()
                nativeLast.set(window.describe())
                if (!window.applied) throw IOException("Native window unavailable: ${window.describe()}")
            }
            if (port == 443 && effectiveMode == 107) {
                if (!configureExperimentalMss(remote)) throw IOException("Experimental TCP_MAXSEG unavailable")
            }
            remote.connect(InetSocketAddress(address, port), 8000)
            if (window != null) nativeLast.set(window.describe())
        } catch (e: Exception) {
            failures.incrementAndGet()
            if (!diagnostic) recordError("TCP $family:$port", e)
            release(remote); reply(out, 5); return
        }
        try {
            reply(out, 0)
            if (diagnostic) diagnosticConnected.incrementAndGet() else tcpCount.incrementAndGet()
            val isMedia = java.util.concurrent.atomic.AtomicBoolean(false)
            val responded = java.util.concurrent.atomic.AtomicBoolean(false)
            val trial = AtomicReference<AdaptivePolicy.Trial?>(null)
            val helloSentAt = AtomicLong(0)
            val trialBytes = AtomicLong(0)
            val lastDownAt = AtomicLong(0)
            val lastUpAt = AtomicLong(0)
            val outcomeReported = java.util.concurrent.atomic.AtomicBoolean(false)
            val clientEnded = java.util.concurrent.atomic.AtomicBoolean(false)
            val rewarded = java.util.concurrent.atomic.AtomicBoolean(false)
            val mediaCounted = java.util.concurrent.atomic.AtomicBoolean(false)
            val countedUp = if (diagnostic) AtomicLong() else tcpUp
            val firstServerType = AtomicLong(-1)
            val learning = if (diagnosticMode == null) adaptive else null
            if (!diagnostic && port == 443 && effectiveMode > 0) remote.soTimeout = 1000
            val up = workers.submit {
                try {
                    val target = remote.getOutputStream()
                    if (port == 443 && effectiveMode > 0) TlsRecordSplit.sendFirst(input, target, effectiveMode,
                        onHello = { host ->
                            // Only keep the experiment active for media CDN traffic.
                            // The pre-connect clamp necessarily affects the SYN for other HTTPS sessions.
                            if (!TlsRecordSplit.isMediaHost(host)) releaseWindow()
                            if (diagnosticMode == null) {
                                if (host == null) tlsUnknown.incrementAndGet()
                                if (host != null && TlsRecordSplit.isMediaHost(host)) {
                                    isMedia.set(true)
                                    mediaSessions.incrementAndGet()
                                    startMediaProbe(host, address)
                                }
                            }
                        }, onRecord = { host, size ->
                            if (TlsRecordSplit.isMediaHost(host)) {
                                if (diagnostic) probeHelloBytes.set(size.toLong()) else mediaHelloBytes.set(size.toLong())
                            }
                        }, onExtensions = { _, details ->
                            if (diagnostic) probeExtensions.set(details) else appExtensions.set(details)
                        }, onMicro = { mode, count ->
                            if (!diagnostic) {
                                microConnections.incrementAndGet()
                                microParts.addAndGet(count.toLong())
                                microLast.set("${TlsRecordSplit.microLabel(mode)} · chunks/records=$count")
                            }
                        }, selectMode = if (learning != null) { host ->
                            val chosen = learning.choose(host)
                            trial.set(chosen)
                            chosen?.mode ?: if (splitOffset == 320) 104 else 0
                        } else null) { if (diagnosticMode == null) splits.incrementAndGet() }
                    if (trial.get() != null || isMedia.get()) helloSentAt.set(System.nanoTime())
                    copyCounted(input, target, countedUp) {
                        lastUpAt.set(System.nanoTime())
                        if (trialBytes.get() > 0) releaseWindow()
                    }
                    clientEnded.set(true)
                    runCatching { remote.shutdownOutput() }
                } catch (_: Exception) { clientEnded.set(true); release(remote) }
            }
            try {
                val stream = remote.getInputStream()
                val buffer = ByteArray(16384)
                while (!closed) {
                    val n = try { stream.read(buffer) } catch (e: SocketTimeoutException) {
                        val sent = helloSentAt.get()
                        val now = System.nanoTime()
                        val t = trial.get()
                        val total = trialBytes.get()
                        if (sent > 0 && total == 0L && now - sent >= 12_000_000_000L) {
                            if (t != null) adaptiveTimeouts.incrementAndGet()
                            if (isMedia.get()) mediaHandshakeTimeouts.incrementAndGet()
                            if (t != null && outcomeReported.compareAndSet(false, true)) adaptive?.failure(t)
                            break
                        }
                        // A TLS reply alone is not evidence that a video request completed.
                        // Report a stalled low-volume media connection once, without replaying it.
                        val downAt = lastDownAt.get()
                        val upAt = lastUpAt.get()
                        if (splitOffset != 320 && t?.group == "media" && sent > 0 && total in 1 until t.threshold &&
                            now - maxOf(sent, downAt, upAt) >= 18_000_000_000L &&
                            upAt > downAt && !clientEnded.get() &&
                            outcomeReported.compareAndSet(false, true)) {
                            mediaStalls.incrementAndGet()
                            adaptive?.failure(t)
                            break
                        }
                        continue
                    }
                    if (n < 0) break
                    out.write(buffer, 0, n)
                    if (!diagnostic) tcpDown.addAndGet(n.toLong())
                    if (isMedia.get()) {
                        if (n > 0 && firstServerType.compareAndSet(-1, (buffer[0].toInt() and 255).toLong())) {
                            when (firstServerType.get()) {
                                22L -> mediaServerHandshake.incrementAndGet()
                                21L -> mediaServerAlert.incrementAndGet()
                                else -> mediaServerOther.incrementAndGet()
                            }
                        }
                        if (responded.compareAndSet(false, true)) mediaResponded.incrementAndGet()
                        mediaDown.addAndGet(n.toLong())
                    }
                    lastDownAt.set(System.nanoTime())
                    val total = trialBytes.addAndGet(n.toLong())
                    if (total >= 16384L) releaseWindow()
                    val t = trial.get()
                    if (isMedia.get() && total >= 262144L && mediaCounted.compareAndSet(false, true)) mediaStrong.incrementAndGet()
                    if (t != null && total >= t.threshold && rewarded.compareAndSet(false, true)) {
                        if (outcomeReported.compareAndSet(false, true)) adaptive?.success(t)
                    }
                }
                out.flush()
            } finally {
                if (!closed && !clientEnded.get() && helloSentAt.get() > 0 && trialBytes.get() == 0L &&
                    outcomeReported.compareAndSet(false, true)) {
                    trial.get()?.let { adaptive?.failure(it) }
                }
                if (window != null && window.applied) nativeLast.set(window.describe())
                if (isMedia.get()) {
                    if (!responded.get()) mediaNoResponse.incrementAndGet()
                    else if (trialBytes.get() < 262144L) mediaShort.incrementAndGet()
                }
                release(client); release(remote); up.cancel(true)
            }
        } finally { release(remote) }
    }

    private fun udp(control: DataInputStream, out: DataOutputStream) {
        val relay = track(DatagramSocket(0, loop))
        val internet = try { track(DatagramSocket(null as SocketAddress?)) } catch (e: Exception) { release(relay); throw e }
        try {
            if (!vpn.protect(internet)) throw IOException("Cannot protect UDP socket")
            network.bindSocket(internet)
            internet.bind(InetSocketAddress(0))
            reply(out, 0, loop, relay.localPort)
            val client = java.util.concurrent.atomic.AtomicReference<InetSocketAddress?>()
            val destinations = ConcurrentHashMap.newKeySet<InetSocketAddress>()
            val upstream = workers.submit {
                val buffer = ByteArray(65535)
                try {
                    while (!closed && !relay.isClosed) {
                        val packet = DatagramPacket(buffer, buffer.size)
                        relay.receive(packet)
                        val sender = packet.socketAddress as InetSocketAddress
                        if (!sender.address.isLoopbackAddress) continue
                        client.compareAndSet(null, sender)
                        if (client.get() != sender) continue
                        try {
                            val data = DataInputStream(ByteArrayInputStream(packet.data, packet.offset, packet.length))
                            if (data.readUnsignedShort() != 0 || data.readUnsignedByte() != 0) continue
                            val address = data.address()
                            val port = data.readUnsignedShort()
                            if (suppressQuic && port == 443) { quicDropped.incrementAndGet(); continue }
                            val target = InetSocketAddress(address, port)
                            if (destinations.size >= 256 && target !in destinations) continue
                            destinations.add(target)
                            val payload = data.readBytes()
                            internet.send(DatagramPacket(payload, payload.size, target))
                            udpCount.incrementAndGet()
                            if (port == 443) udp443Up.addAndGet(payload.size.toLong())
                            if (port == 53) dnsSent.incrementAndGet()
                        } catch (e: Exception) { udpErrors.incrementAndGet(); recordError("UDP send", e) }
                    }
                } catch (_: IOException) {}
            }
            val downstream = workers.submit {
                val buffer = ByteArray(65535)
                try {
                    while (!closed && !internet.isClosed) {
                        val packet = DatagramPacket(buffer, buffer.size)
                        internet.receive(packet)
                        if (packet.socketAddress !in destinations) continue
                        val target = client.get() ?: continue
                        val bytes = ByteArrayOutputStream()
                        val response = DataOutputStream(bytes)
                        val ip = packet.address.address
                        response.write(byteArrayOf(0, 0, 0, if (ip.size == 4) 1 else 4))
                        response.write(ip); response.writeShort(packet.port)
                        response.write(packet.data, packet.offset, packet.length)
                        val payload = bytes.toByteArray()
                        relay.send(DatagramPacket(payload, payload.size, target))
                        udpReplies.incrementAndGet()
                        if (packet.port == 443) udp443Down.addAndGet(packet.length.toLong())
                        if (packet.port == 53) dnsReplies.incrementAndGet()
                    }
                } catch (_: IOException) {}
            }
            try { while (control.read() != -1) {} }
            finally { release(relay); release(internet); upstream.cancel(true); downstream.cancel(true) }
        } finally { release(relay); release(internet) }
    }

    override fun close() {
        closed = true
        release(server)
        sockets.toList().forEach { release(it) }
        workers.shutdownNow()
    }
}
