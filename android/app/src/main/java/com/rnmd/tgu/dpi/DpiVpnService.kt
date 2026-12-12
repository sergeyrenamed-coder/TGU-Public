package com.rnmd.tgu.dpi

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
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
    private val tick = object : Runnable {
        override fun run() {
            val socks = proxy ?: return
            if (!runCatching { TProxyService.TProxyIsRunning() }.getOrDefault(false)) {
                finish("Ошибка TUN. DPI выключен.")
                return
            }
            DpiRuntime.set(DpiStatus("TCP ${socks.tcpCount.get()} · Split ${socks.splits.get()} · UDP ${socks.udpCount.get()} · Ошибки ${socks.errors.get()}", active = true))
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
            require(offset in listOf(0, 1, 2, 8))
            val connectivity = getSystemService(ConnectivityManager::class.java)
            val dns = connectivity.getLinkProperties(connectivity.activeNetwork)?.dnsServers.orEmpty()
            val builder = Builder().setSession("TGU DPI Lab").setMtu(1500)
                .addAddress("198.18.0.1", 30).addRoute("0.0.0.0", 0)
                .addAddress("fd00:198:18::1", 64).addRoute("::", 0)
            if (Build.VERSION.SDK_INT >= 29) builder.setMetered(false)
            dns.forEach { builder.addDnsServer(it) }
            var count = 0
            for (app in apps.distinct()) {
                try { builder.addAllowedApplication(app); count++ } catch (_: android.content.pm.PackageManager.NameNotFoundException) {}
            }
            require(count > 0) { "Выбранные приложения не установлены" }
            val socks = LocalDpiSocks(this, offset, intent.getBooleanExtra(QUIC, true))
            proxy = socks
            socks.start()
            val fd = builder.establish() ?: error("VPN не разрешён")
            tun = fd
            val config = java.io.File(cacheDir, "dpi-tun.yml")
            config.writeText("""
                tunnel:
                  mtu: 1500
                  ipv4: 198.18.0.1
                  ipv6: 'fd00:198:18::1'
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
        } catch (e: Exception) { finish("Ошибка: ${e.message ?: e.javaClass.simpleName}") }
          catch (e: LinkageError) { finish("Не удалось загрузить TUN: ${e.javaClass.simpleName}") }
        return START_NOT_STICKY
    }

    private fun cleanup() {
        handler.removeCallbacks(tick)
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
