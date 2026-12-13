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
import com.rnmd.tgu.account.RnmdAccountRepository
import com.rnmd.tgu.account.RnmdIdClient
import io.github.jan.supabase.auth.auth
import io.github.jan.supabase.auth.status.SessionStatus
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.first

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
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var licenseJob: Job? = null
    private var licensedUser: String? = null
    private fun session() = (RnmdIdClient.get(applicationContext).auth.sessionStatus.value
        as? SessionStatus.Authenticated)?.session

    // Initializing/RefreshFailure are not a sign-out. Keep the existing
    // verified connection during transient auth refresh, but never authorize a
    // new connection or extend the verification interval without a server check.
    private fun sessionInvalidFor(expectedUser: String): Boolean =
        when (val status = RnmdIdClient.get(applicationContext).auth.sessionStatus.value) {
            is SessionStatus.NotAuthenticated -> true
            is SessionStatus.Authenticated -> status.session.user?.id != expectedUser
            else -> false
        }

    private suspend fun verifiedSession(expectedUser: String): io.github.jan.supabase.auth.user.UserSession? {
        val status = withTimeoutOrNull(15_000L) {
            RnmdIdClient.get(applicationContext).auth.sessionStatus.first {
                it is SessionStatus.Authenticated || it is SessionStatus.NotAuthenticated
            }
        }
        return (status as? SessionStatus.Authenticated)?.session?.takeIf { it.user?.id == expectedUser }
    }

    private suspend fun verifyPlus(expectedUser: String): Boolean {
        val current = verifiedSession(expectedUser) ?: return false
        val allowed = try {
            withContext(Dispatchers.IO) {
                RnmdAccountRepository(applicationContext).hasTguPlus(current.accessToken, expectedUser)
            }
        } catch (e: CancellationException) { throw e }
          catch (_: Exception) { false }
        return allowed && !sessionInvalidFor(expectedUser) && verifiedSession(expectedUser) != null
    }
    private val tick = object : Runnable {
        override fun run() {
            val socks = proxy ?: return
            val owner = licensedUser
            if (owner == null || sessionInvalidFor(owner)) {
                finish("DPI отключён: требуется активная лицензия TGU+.")
                return
            }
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
        if (tun != null || licenseJob?.isActive == true) return START_NOT_STICKY
        try {
            val manager = getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(NotificationChannel(CHANNEL, "TGU DPI", NotificationManager.IMPORTANCE_LOW))
            val stop = PendingIntent.getService(this, 42, Intent(this, DpiVpnService::class.java).setAction(STOP),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val notification = Notification.Builder(this, CHANNEL).setSmallIcon(android.R.drawable.stat_sys_warning)
                .setContentTitle("TGU DPI").setContentText("Локальная обработка выбранных приложений")
                .setOngoing(true).addAction(Notification.Action.Builder(null, "Выключить", stop).build()).build()
            if (Build.VERSION.SDK_INT >= 34) startForeground(NOTIFICATION, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            else startForeground(NOTIFICATION, notification)
            DpiRuntime.set(DpiStatus("Проверка TGU+…", busy = true))
            val apps = intent.getStringArrayListExtra(APPS).orEmpty().filter { it in DpiRuntime.apps }
            require(apps.isNotEmpty()) { "Выбери приложения" }
            licenseJob = scope.launch {
                val id = session()?.user?.id
                if (id.isNullOrBlank() || !verifyPlus(id)) {
                    finish("DPI недоступен: не удалось подтвердить TGU+.")
                    return@launch
                }
                licensedUser = id
                try {
                    startAuthorized(apps)
                } catch (e: Exception) {
                    finish("Ошибка DPI: ${e.message ?: e.javaClass.simpleName}")
                    return@launch
                } catch (e: LinkageError) {
                    finish("Не удалось загрузить TUN: ${e.javaClass.simpleName}")
                    return@launch
                }
                while (isActive) {
                    delay(60_000)
                    if (!verifyPlus(id)) {
                        finish("DPI отключён: не удалось подтвердить TGU+.")
                        return@launch
                    }
                }
            }
        } catch (e: Exception) { finish("Ошибка: ${e.message ?: e.javaClass.simpleName}") }
        return START_NOT_STICKY
    }

    private fun startAuthorized(apps: List<String>) {
            val offset = 320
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
            val builder = Builder().setSession("TGU DPI").setMtu(1500)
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
            // Stable mode: tested 4 B first, bounded alternatives only after failures.
            val adaptive = AdaptivePolicy(stableMicro = true)
            val suppressQuic = apps.any { it != "com.discord" }
            val socks = LocalDpiSocks(this, network, offset, suppressQuic, adaptive)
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
    }

    private fun cleanup() {
        handler.removeCallbacks(tick)
        licenseJob?.cancel()
        licenseJob = null
        licensedUser = null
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
        scope.cancel()
        if (DpiRuntime.state.value.active || DpiRuntime.state.value.busy) DpiRuntime.set(DpiStatus())
        super.onDestroy()
    }
}
