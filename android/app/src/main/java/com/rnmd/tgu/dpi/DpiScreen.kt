package com.rnmd.tgu.dpi

import android.app.Activity
import android.content.Intent
import android.net.VpnService
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

@Composable
internal fun DpiScreen() {
    val foreground = Color(0xFFF5F5F5)
    val muted = Color(0xFFA3A3A3)
    val context = LocalContext.current
    val prefs = remember { context.getSharedPreferences("dpi_lab", 0) }
    val installed = remember { DpiRuntime.apps.filterKeys { runCatching { context.packageManager.getApplicationInfo(it, 0) }.isSuccess } }
    var selected by remember { mutableStateOf(prefs.getStringSet("apps", setOf("com.google.android.youtube", "com.discord")).orEmpty().intersect(installed.keys)) }
    var split by remember { mutableStateOf(prefs.getInt("split", 1)) }
    var quic by remember { mutableStateOf(prefs.getBoolean("quic", true)) }
    val status by DpiRuntime.state.collectAsState()
    fun start() {
        DpiRuntime.set(DpiStatus("Запуск…", busy = true))
        try {
            context.startForegroundService(Intent(context, DpiVpnService::class.java).setAction(DpiVpnService.START)
                .putStringArrayListExtra(DpiVpnService.APPS, ArrayList(selected))
                .putExtra(DpiVpnService.SPLIT, split).putExtra(DpiVpnService.QUIC, quic))
        } catch (e: Exception) { DpiRuntime.set(DpiStatus("Ошибка запуска: ${e.javaClass.simpleName}")) }
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (it.resultCode == Activity.RESULT_OK) start()
        else DpiRuntime.set(DpiStatus("VPN не разрешён"))
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(status.label, color = foreground, fontSize = 14.sp, fontWeight = FontWeight.Medium)
        if (status.detail.isNotBlank()) Text(status.detail, color = muted, fontSize = 12.sp)
        Text("Только выбранные приложения. Без удалённого VPN-сервера.", color = muted, fontSize = 12.sp)
        HorizontalDivider(color = Color(0xFF292929))
        Text("Приложения", color = foreground, style = MaterialTheme.typography.titleMedium)
        if (installed.isEmpty()) Text("Установи YouTube, Discord, Chrome или Firefox.", color = muted)
        for ((pkg, label) in installed) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(label, Modifier.weight(1f), color = foreground)
                Switch(checked = pkg in selected, enabled = !status.active && !status.busy, onCheckedChange = {
                    selected = if (it) selected + pkg else selected - pkg
                    prefs.edit().putStringSet("apps", selected).apply()
                })
            }
        }
        HorizontalDivider(color = Color(0xFF292929))
        Text("TLS-стратегия", color = foreground, style = MaterialTheme.typography.titleMedium)
        for ((value, label) in listOf(303 to "RNMD Long ClientHello (Lab)", 302 to "RNMD Native: Window + Media TLS", 301 to "RNMD Native: Window", 200 to "RNMD Adaptive (эксперимент)", 0 to "Контроль", 1 to "TLS Record 1", 2 to "TLS Record 2", 8 to "TLS Record 8",
            101 to "TCP Split 1", 102 to "TCP Split SNI", 103 to "TLS Record SNI", 104 to "Combined SNI", 105 to "Combined + Media TCP", 106 to "Combined + Media TLS", 107 to "Media TLS + MSS 512 (Lab)")) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                RadioButton(selected = split == value, enabled = !status.active && !status.busy, onClick = {
                    split = value; prefs.edit().putInt("split", value).apply()
                })
                Text(label, color = foreground)
            }
        }
        Text("Micro-Split Lab · TCP writes", color = foreground, style = MaterialTheme.typography.titleSmall)
        for ((value, label) in listOf(310 to "TCP Micro 2 B", 311 to "TCP Micro 4 B", 312 to "TCP Micro 8 B", 313 to "TCP Micro 16 B", 314 to "TCP Micro 32 B")) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                RadioButton(selected = split == value, enabled = !status.active && !status.busy, onClick = {
                    split = value; prefs.edit().putInt("split", value).apply()
                })
                Text(label, color = foreground)
            }
        }
        Text("Micro-Split Lab · TLS records", color = foreground, style = MaterialTheme.typography.titleSmall)
        for ((value, label) in listOf(315 to "TLS Micro 2 B", 316 to "TLS Micro 4 B", 317 to "TLS Micro 8 B", 318 to "TLS Micro 16 B", 319 to "TLS Micro 32 B")) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                RadioButton(selected = split == value, enabled = !status.active && !status.busy, onClick = {
                    split = value; prefs.edit().putInt("split", value).apply()
                })
                Text(label, color = foreground)
            }
        }
        HorizontalDivider(color = Color(0xFF292929))
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("Отключить QUIC", color = foreground)
                Text("UDP/443 только выбранных приложений.", color = muted, fontSize = 11.sp)
            }
            Switch(checked = quic, enabled = !status.active && !status.busy, onCheckedChange = {
                quic = it; prefs.edit().putBoolean("quic", it).apply()
            })
        }
        Button(modifier = Modifier.fillMaxWidth().height(48.dp), colors = ButtonDefaults.buttonColors(containerColor = foreground, contentColor = Color(0xFF090909)), enabled = !status.busy && (status.active || selected.isNotEmpty()), onClick = {
            if (status.active) context.startService(Intent(context, DpiVpnService::class.java).setAction(DpiVpnService.STOP))
            else {
                val request = VpnService.prepare(context)
                if (request == null) start() else permission.launch(request)
            }
        }) { Text(if (status.active) "Выключить DPI" else "Включить DPI") }
        if (split in 301..302) Text("Native Lab: выбери только YouTube. Эксперимент с TCP-окном.", color = muted, fontSize = 12.sp)
        if (TlsRecordSplit.isMicroMode(split)) Text("Micro Lab: только YouTube, отключение QUIC обязательно. TCP Micro делит записи в сокет; TLS Micro создаёт короткие TLS-записи. Это не гарантирует отдельные сетевые пакеты.", color = muted, fontSize = 12.sp)
        Text("Проверь видео и сообщения вручную.", color = muted, fontSize = 11.sp)
    }
}
