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
    var diagnostics by remember { mutableStateOf(false) }
    val status by DpiRuntime.state.collectAsState()
    fun start() {
        DpiRuntime.set(DpiStatus("Запуск…", busy = true))
        try {
            context.startForegroundService(Intent(context, DpiVpnService::class.java).setAction(DpiVpnService.START)
                .putStringArrayListExtra(DpiVpnService.APPS, ArrayList(selected)))
        } catch (e: Exception) { DpiRuntime.set(DpiStatus("Ошибка запуска: ${e.javaClass.simpleName}")) }
    }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        if (it.resultCode == Activity.RESULT_OK) start()
        else DpiRuntime.set(DpiStatus("VPN не разрешён"))
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(status.label, color = foreground, fontSize = 16.sp, fontWeight = FontWeight.Medium)
        Text("Локальный DPI · TGU+", color = muted, fontSize = 12.sp)
        Text("YouTube и Discord. Автоматическая стратегия. Без удалённого VPN-сервера.", color = muted, fontSize = 12.sp)
        Button(modifier = Modifier.fillMaxWidth().height(48.dp),
            colors = ButtonDefaults.buttonColors(containerColor = foreground, contentColor = Color(0xFF090909)),
            enabled = !status.busy && (status.active || selected.isNotEmpty()), onClick = {
                if (status.active) context.startService(Intent(context, DpiVpnService::class.java).setAction(DpiVpnService.STOP))
                else {
                    val request = VpnService.prepare(context)
                    if (request == null) start() else permission.launch(request)
                }
            }) { Text(if (status.active) "Выключить DPI" else "Включить DPI") }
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
        TextButton(onClick = { diagnostics = !diagnostics }) {
            Text(if (diagnostics) "Скрыть диагностику" else "Диагностика", color = foreground)
        }
        if (diagnostics && status.detail.isNotBlank()) Text(status.detail, color = muted, fontSize = 12.sp)
    }
}
