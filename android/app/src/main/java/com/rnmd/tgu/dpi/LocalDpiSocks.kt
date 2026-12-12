package com.rnmd.tgu.dpi

import android.net.VpnService
import java.io.*
import java.net.*
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicLong

/** Authenticated loopback SOCKS5. Every outbound socket is protected from the local VPN. */
internal class LocalDpiSocks(
    private val vpn: VpnService, private val splitOffset: Int, private val suppressQuic: Boolean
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
    val splits = AtomicLong()
    val udpCount = AtomicLong()
    val errors = AtomicLong()

    fun start() {
        workers.execute {
            while (!closed) {
                val client = try { server.accept() } catch (_: IOException) { break }
                if (!slots.tryAcquire()) { client.close(); continue }
                try { track(client); workers.execute {
                    try { handle(client) } catch (_: Exception) { if (!closed) errors.incrementAndGet() }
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
        3 -> InetAddress.getByName(String(bytes(readUnsignedByte()), Charsets.US_ASCII))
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
            1 -> connect(client, input, out, address, port)
            3 -> udp(input, out)
            else -> reply(out, 7)
        }
    }

    private fun connect(client: Socket, input: DataInputStream, out: DataOutputStream, address: InetAddress, port: Int) {
        val remote = track(Socket())
        try {
            if (!vpn.protect(remote)) throw IOException("Cannot protect TCP socket")
            remote.tcpNoDelay = true
            client.tcpNoDelay = true
            remote.connect(InetSocketAddress(address, port), 8000)
        } catch (e: Exception) { release(remote); reply(out, 5); throw e }
        try {
            reply(out, 0)
            tcpCount.incrementAndGet()
            val up = workers.submit {
                try {
                    val target = remote.getOutputStream()
                    if (port == 443 && splitOffset > 0) TlsRecordSplit.sendFirst(input, target, splitOffset) { splits.incrementAndGet() }
                    input.copyTo(target, 16384)
                    runCatching { remote.shutdownOutput() }
                } catch (_: Exception) { release(remote) }
            }
            try { remote.getInputStream().copyTo(out, 16384); out.flush() }
            finally { release(client); release(remote); up.cancel(true) }
        } finally { release(remote) }
    }

    private fun udp(control: DataInputStream, out: DataOutputStream) {
        val relay = track(DatagramSocket(0, loop))
        val internet = try { track(DatagramSocket(null as SocketAddress?)) } catch (e: Exception) { release(relay); throw e }
        try {
            if (!vpn.protect(internet)) throw IOException("Cannot protect UDP socket")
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
                            if (suppressQuic && port == 443) continue
                            val target = InetSocketAddress(address, port)
                            if (destinations.size >= 256 && target !in destinations) continue
                            destinations.add(target)
                            val payload = data.readBytes()
                            internet.send(DatagramPacket(payload, payload.size, target))
                            udpCount.incrementAndGet()
                        } catch (_: Exception) { if (!closed) errors.incrementAndGet() }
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
