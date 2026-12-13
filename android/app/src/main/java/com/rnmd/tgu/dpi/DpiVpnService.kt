package com.rnmd.tgu.dpi

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.VpnService
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import hev.htproxy.TProxyService

class DpiVpnService : VpnService() {
    companion object {
        const val START = "com.rnmd.tgu.dpi.START"
        const val STOP = "com.rnmd.tgu.dpi.STOP"
        const val APPS = "apps"
        const val SPLIT = "split"
        const val QUIC = "quic"
        private const val CHANNEL = "tgu_dpi"
        private const val NOTIFICATION = 4207
    }
    private val handler = Handler(Looper.getMainLooper())
    private var tun: ParcelFileDescriptor? = null
    private var proxy: LocalDpiSocks? = null
    private var nativeStarted = false
    private var ipv6Enabled = true
    private var boundNetwork: android.net.Network? = null
    private val tick = object : Runnable {
        override fun run() {
            val socks = proxy ?: return
            val connectivity = getSystemService(ConnectivityManager::class.java)
            val caps = boundNetwork?.let { connectivity.getNetworkCapabilities(it) }
            if (caps == null || !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) ||
                !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)) {
                finish("Физическая сеть потеряна. Включи DPI повторно.")
                return
            }
            if (!runCatching { TProxyService.TProxyIsRunning() }.getOrDefault(false)) {
                finish("Ошибка TUN. DPI выключен.")
                return
            }
            DpiRuntime.set(DpiStatus(
                "DPI включён", active = true,
                detail = "Маршрут: ${if (ipv6Enabled) "IPv4 + IPv6" else "IPv4 (IPv6 недоступен)"}\n" +
                    "TCP: ${socks.tcpCount.get()}/${socks.tcpAttempts.get()} · ошибок TCP: ${socks.tcpFailures.get()}\n" +
                    "TCP трафик: ↑${socks.tcpUp.get()} B ↓${socks.tcpDown.get()} B · Split: ${socks.splits.get()}\n" +
                    "Adaptive: ${socks.adaptiveSummary()} · timeout: ${socks.adaptiveTimeouts.get()}\n" +
                    "Micro Lab: соединений ${socks.microConnections.get()} · chunks/records ${socks.microParts.get()} · ${socks.microLast.get()}\n" +
                    "Native Core: ${if (NativeDpiCore.available) "JNI OK" else "недоступен"} · window: ${socks.nativeApplied.get()} / отказ ${socks.nativeRejected.get()} · снято ${socks.nativeReleased.get()} / ошибка ${socks.nativeReleaseErrors.get()}\n" +
                    "Native TCP: ${socks.nativeLast.get()}\n" +
                    "MSS 512: принято ОС ${socks.mssApplied.get()} · отказ ${socks.mssRejected.get()}\n" +
                    "GoogleVideo TLS: ${socks.mediaSessions.get()} · ответ: ${socks.mediaResponded.get()} · закрыто без ответа: ${socks.mediaNoResponse.get()} · ↓${socks.mediaDown.get()} B\n" +
                    "UDP: ${socks.udpCount.get()} → / ${socks.udpReplies.get()} ← · DNS: ${socks.dnsSent.get()} → / ${socks.dnsReplies.get()} ←\n" +
                    "CDN ClientHello: app ${socks.mediaHelloBytes.get()} B / probe ${socks.probeHelloBytes.get()} B (последние записи)\n" +
                    "CDN extensions app: ${socks.appExtensions.get()}\nCDN extensions probe: ${socks.probeExtensions.get()}\n" +
                    "CDN первый байт: handshake ${socks.mediaServerHandshake.get()} · alert ${socks.mediaServerAlert.get()} · прочее ${socks.mediaServerOther.get()} · timeout ${socks.mediaHandshakeTimeouts.get()}\n" +
                    "Диагностический TCP: ${socks.diagnosticConnected.get()}/${socks.diagnosticAttempts.get()} · ошибок ${socks.diagnosticFailures.get()}\n" +
                    "Media ≥256 KiB: ${socks.mediaStrong.get()} · короткие: ${socks.mediaShort.get()} · зависания: ${socks.mediaStalls.get()} · TLS без SNI: ${socks.tlsUnknown.get()}\n" +
                    "UDP/443: ↑${socks.udp443Up.get()} B ↓${socks.udp443Down.get()} B\n" +
                    "QUIC отброшено: ${socks.quicDropped.get()} · SOCKS ошибки: ${socks.protocolErrors.get()} · UDP ошибки: ${socks.udpErrors.get()}\n" +
                    "Последняя ошибка: ${socks.lastError.get()}\nHTTPS: напрямую / через SOCKS (фикс. профиль)\n${socks.probe.get()}\n" +
                    "GoogleVideo: TLS тест на одном IP\n${socks.mediaProbe.get()}"
            ))
            handler.postDelayed(this, 1000)
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action != START) { finish(); return START_NOT_STICKY }
        if (tun != null) return START_NOT_STICKY
        try {
            val manager = getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(NotificationChannel(CHANNEL, "TGU DPI", NotificationManager.IMPORTANCE_LOW))
            val stop = PendingIntent.getService(this, 42, Intent(this, DpiVpnService::class.java).setAction(STOP),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val notification = Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_warning)
                .setContentTitle("TGU DPI Lab").setContentText("Локальная обработка выбранных приложений")
                .setOngoing(true).addAction(Notification.Action.Builder(null, "Выключить", stop).build()).build()
            if (Build.VERSION.SDK_INT >= 34) startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            else startForeground(NOTIFICATION, notification)
            DpiRuntime.set(DpiStatus("Запуск…", busy = true))
            val apps = intent.getStringArrayListExtra(APPS).orEmpty().filter { it in DpiRuntime.apps }
            require(apps.isNotEmpty()) { "Выбери приложения" }
            val offset = intent.getIntExtra(SPLIT, 1)
            if (offset in 301..302) {
                require(apps.toSet() == setOf("com.google.android.youtube")) {
                    "Native Lab: выбери только YouTube"
                }
                check(NativeDpiCore.available) { "Не удалось загрузить RNMD Native Core" }
            }
            if (TlsRecordSplit.isMicroMode(offset)) {
                require(apps.toSet() == setOf("com.google.android.youtube")) {
                    "Micro-Split Lab: выбери только YouTube"
                }
                require(intent.getBooleanExtra(QUIC, true)) {
                    "Micro-Split Lab: включи отключение QUIC"
                }
            }
            require(offset in listOf(0, 1, 2, 8, 101, 102, 103, 104, 105, 106, 107, 200, 301, 302, 303) + (310..319).toList())
            val connectivity = getSystemService(ConnectivityManager::class.java)
            fun usable(n: android.net.Network): Boolean {
                val caps = connectivity.getNetworkCapabilities(n) ?: return false
                return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
                    caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            }
            val network = connectivity.activeNetwork?.takeIf(::usable)
                ?: connectivity.allNetworks.filter(::usable).firstOrNull {
                    connectivity.getNetworkCapabilities(it)?.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true
                }
                ?: connectivity.allNetworks.firstOrNull(::usable)
                ?: error("Нет физической сети Wi-Fi/мобильной связи")
            boundNetwork = network
            val link = connectivity.getLinkProperties(network)
            val dns = link?.dnsServers.orEmpty()
            val hasIpv6Default = link?.routes?.any {
                it.isDefaultRoute && it.destination.address is java.net.Inet6Address
            } == true
            val hasIpv4Dns = dns.any { it is java.net.Inet4Address }
            // Do not announce a default IPv6 route over an IPv4-only link.
            // Keep dual-stack when link information is missing or DNS requires IPv6.
            ipv6Enabled = link == null || hasIpv6Default ||
                (!hasIpv4Dns && dns.any { it is java.net.Inet6Address })
            val builder = Builder().setSession("TGU DPI Lab").setMtu(1500)
                .addAddress("198.18.0.1", 30).addRoute("0.0.0.0", 0)
                .setUnderlyingNetworks(arrayOf(network))
            if (ipv6Enabled) builder.addAddress("fd00:198:18::1", 64).addRoute("::", 0)
            if (Build.VERSION.SDK_INT >= 29) builder.setMetered(
                connectivity.getNetworkCapabilities(network)?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) != true
            )
            dns.filter { ipv6Enabled || it is java.net.Inet4Address }.forEach { builder.addDnsServer(it) }
            var count = 0
            for (app in apps.distinct()) {
                try { builder.addAllowedApplication(app); count++ } catch (_: android.content.pm.PackageManager.NameNotFoundException) {}
            }
            require(count > 0) { "Выбранные приложения не установлены" }
            val adaptive = if (offset == 200) {
                val signature = (connectivity.getNetworkCapabilities(network)?.let {
                    listOf(it.hasTransport(NetworkCapabilities.TRANSPORT_WIFI), it.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR))
                }.toString() + "|" + link?.routes?.map { it.toString() }?.sorted().toString() + "|" +
                    dns.map { it.hostAddress }.sortedBy { it }.toString())
                val key = java.security.MessageDigest.getInstance("SHA-256")
                    .digest(signature.toByteArray()).joinToString("") { "%02x".format(it.toInt() and 255) }.take(24)
                val prefs = getSharedPreferences("dpi_adaptive_v1", MODE_PRIVATE)
                AdaptivePolicy(
                    initialMediaMode = 106,
                    restore = { group ->
                        val k = "$key:$group"
                        if (System.currentTimeMillis() - prefs.getLong("$k:time", 0) in 0..86_400_000L)
                            prefs.getInt(k, -1).takeIf { it >= 0 } else null
                    },
                    persist = { group, mode ->
                        val k = "$key:$group"
                        prefs.edit().putInt(k, mode).putLong("$k:time", System.currentTimeMillis()).apply()
                    },
                    forget = { group ->
                        val k = "$key:$group"
                        prefs.edit().remove(k).remove("$k:time").apply()
                    }
                )
            } else null
            val socks = LocalDpiSocks(this, network, offset, intent.getBooleanExtra(QUIC, true), adaptive)
            proxy = socks
            socks.start()
            val fd = builder.establish() ?: error("VPN не разрешён")
            tun = fd
            val config = java.io.File(cacheDir, "dpi-tun.yml")
            config.writeText("""
                tunnel:
                  mtu: 1500
                  ipv4: 198.18.0.1
                  ${if (ipv6Enabled) "ipv6: 'fd00:198:18::1'" else "# IPv4 only"}
                socks5:
                  address: 127.0.0.1
                  port: ${socks.port}
                  username: '${socks.user}'
                  password: '${socks.password}'
                  udp: 'udp'
                misc:
                  max-session-count: 96
                  connect-timeout: 8000
                  log-level: error
            """.trimIndent())
            nativeStarted = TProxyService.TProxyStartService(config.absolutePath, fd.fd)
            check(nativeStarted) { "Не удалось запустить TUN" }
            DpiRuntime.set(DpiStatus("Включен · ожидание трафика", active = true))
            handler.postDelayed(tick, 1000)
            socks.runProbe()
        } catch (e: Exception) { finish("Ошибка: ${e.message ?: e.javaClass.simpleName}") }
          catch (e: LinkageError) { finish("Не удалось загрузить TUN: ${e.javaClass.simpleName}") }
        return START_NOT_STICKY
    }

    private fun cleanup() {
        handler.removeCallbacks(tick)
        boundNetwork = null
        if (nativeStarted) runCatching { TProxyService.TProxyStopService() }
        nativeStarted = false
        runCatching { tun?.close() }; tun = null
        runCatching { proxy?.close() }; proxy = null
        java.io.File(cacheDir, "dpi-tun.yml").delete()
    }
    private fun finish(message: String = "Выключен") {
        cleanup()
        DpiRuntime.set(DpiStatus(message))
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }
    override fun onRevoke() { finish("VPN отключён системой") }
    override fun onDestroy() {
        cleanup()
        if (DpiRuntime.state.value.active || DpiRuntime.state.value.busy) DpiRuntime.set(DpiStatus())
        super.onDestroy()
    }
}
