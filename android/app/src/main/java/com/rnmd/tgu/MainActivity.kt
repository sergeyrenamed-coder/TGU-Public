package com.rnmd.tgu

import android.content.Intent
import com.rnmd.tgu.dpi.DpiScreen
import com.rnmd.tgu.dpi.DpiRuntime
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.ui.graphics.lerp
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.TextButton
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp
import com.rnmd.tgu.diagnostics.NetworkDiagnostics
import com.rnmd.tgu.diagnostics.NetworkReport
import com.rnmd.tgu.proxy.LocalProxyRuntime
import com.rnmd.tgu.proxy.LocalProxyService
import com.rnmd.tgu.proxy.LocalProxySettingsStore
import com.rnmd.tgu.proxy.LocalProxySnapshot
import com.rnmd.tgu.proxy.LocalProxyStatus
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.delay
import com.rnmd.tgu.account.RnmdAccountRepository
import com.rnmd.tgu.account.RnmdAccountSnapshot
import com.rnmd.tgu.account.RnmdIdClient
import com.rnmd.tgu.account.TelegramNativeLogin
import io.github.jan.supabase.SupabaseClient
import io.github.jan.supabase.auth.auth
import io.github.jan.supabase.auth.status.SessionStatus
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter

private val TguBackground = Color(0xFF090909)
private val TguPanel = Color(0xFF151515)
private val TguPanelRaised = Color(0xFF202020)
private val TguStroke = Color(0xFF333333)
private val TguText = Color(0xFFF5F5F5)
private val TguMuted = Color(0xFFA3A3A3)
private val TguGreen = Color(0xFFF5F5F5)
private val TguBlue = Color(0xFFD4D4D4)
private val TguRed = Color(0xFFE0E0E0)
private val TguAmber = Color(0xFFD4D4D4)

class MainActivity : ComponentActivity() {
    private lateinit var rnmdClient: SupabaseClient
    private val accountScreenRequested = mutableStateOf(false)
    private val resumeCounter = mutableStateOf(0)
    private val authJob = SupervisorJob()
    private val authScope = CoroutineScope(Dispatchers.Main.immediate + authJob)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        rnmdClient = RnmdIdClient.get(applicationContext)
        handleAuthRedirect(intent)
        window.statusBarColor = android.graphics.Color.rgb(9, 9, 9)
        window.navigationBarColor = android.graphics.Color.rgb(9, 9, 9)
        setContent { TguTheme { TguScreen(rnmdClient, accountScreenRequested.value, resumeCounter.value) } }
    }

    override fun onResume() {
        super.onResume()
        resumeCounter.value++
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        if (::rnmdClient.isInitialized) handleAuthRedirect(intent)
    }

    private fun handleAuthRedirect(intent: Intent) {
        val data = intent.data ?: return

        if (TelegramNativeLogin.isCallback(data)) {
            accountScreenRequested.value = true
            authScope.launch {
                try {
                    TelegramNativeLogin.complete(this@MainActivity, data, rnmdClient)
                    Toast.makeText(
                        this@MainActivity,
                        "Вход в RNMD ID выполнен.",
                        Toast.LENGTH_SHORT,
                    ).show()
                } catch (_: Exception) {
                    Toast.makeText(
                        this@MainActivity,
                        "Не удалось завершить вход Telegram. Вернись в аккаунт и попробуй ещё раз.",
                        Toast.LENGTH_LONG,
                    ).show()
                }
            }
            return
        }

                                                                          
        if (data.scheme != "tgu" || data.host != "auth" || data.path != "/callback") return
        accountScreenRequested.value = true

        val oauthError = data.getQueryParameter("error_description")
            ?: data.getQueryParameter("error")
        if (!oauthError.isNullOrBlank()) {
            Toast.makeText(this, "Вход через Telegram не завершён.", Toast.LENGTH_LONG).show()
            return
        }

        val code = data.getQueryParameter("code") ?: return
        authScope.launch {
            try {
                rnmdClient.auth.exchangeCodeForSession(code)
                Toast.makeText(this@MainActivity, "Вход в RNMD ID выполнен.", Toast.LENGTH_SHORT).show()
            } catch (_: Exception) {
                Toast.makeText(this@MainActivity, "Не удалось подтвердить вход. Попробуй ещё раз.", Toast.LENGTH_LONG).show()
            }
        }
    }

    override fun onDestroy() {
        authJob.cancel()
        super.onDestroy()
    }
}

@Composable
private fun TguTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = TguText,
            onPrimary = TguBackground,
            background = TguBackground,
            onBackground = TguText,
            surface = TguPanel,
            onSurface = TguText,
            secondary = TguMuted,
            error = TguRed,
        ),
        content = content,
    )
}

private enum class TguPage { HOME, DIAGNOSTICS, ACCOUNT, SETTINGS, DPI }

@Composable
private fun TguScreen(rnmdClient: SupabaseClient, openAccount: Boolean, resumeCounter: Int) {
    var page by remember { mutableStateOf(if (openAccount) TguPage.ACCOUNT else TguPage.HOME) }
    LaunchedEffect(openAccount) { if (openAccount) page = TguPage.ACCOUNT }
    val context = LocalContext.current
    val authStatus by rnmdClient.auth.sessionStatus.collectAsState()
    val session = (authStatus as? SessionStatus.Authenticated)?.session
    val userId = session?.user?.id
    val token = session?.accessToken
    val repository = remember { RnmdAccountRepository(context.applicationContext) }
    // A missing result is NOT a Free entitlement. Keep a single result for all screens,
    // scoped to the current account, not to an individual composable or access token.
    var hasPlus by remember(userId) { mutableStateOf<Boolean?>(null) }
    var licenseError by remember(userId) { mutableStateOf(false) }
    var licenseRefresh by remember { mutableStateOf(0) }
    LaunchedEffect(userId, token, resumeCounter, licenseRefresh) {
        if (userId.isNullOrBlank() || token.isNullOrBlank()) return@LaunchedEffect
        var registered = false
        while (true) {
            try {
                val result = withContext(Dispatchers.IO) {
                    if (!registered) {
                        repository.registerCurrentDevice(token, BuildConfig.VERSION_NAME)
                    }
                    repository.hasTguPlus(token, userId)
                }
                registered = true
                hasPlus = result
                licenseError = false
            } catch (e: kotlinx.coroutines.CancellationException) { throw e }
              catch (_: Exception) {
                registered = false
                hasPlus = null
                licenseError = true
            }
            delay(if (licenseError) 5_000L else 30_000L)
        }
    }
    val dpiPage = page == TguPage.DPI && hasPlus == true
    Column(Modifier.fillMaxSize().background(TguBackground)) {
        Box(Modifier.weight(1f)) {
            when (page) {
                TguPage.HOME -> HomeScreen(onSettings = { page = TguPage.SETTINGS }, onDpi = if (hasPlus == true) ({ page = TguPage.DPI }) else null)
                TguPage.DPI -> if (dpiPage) Column(Modifier.fillMaxSize()) {
                    ScreenHeader("DPI", "TGU+", onBack = { page = TguPage.HOME })
                    DpiScreen()
                } else HomeScreen(onSettings = { page = TguPage.SETTINGS }, onDpi = null)
                TguPage.DIAGNOSTICS -> Column(Modifier.fillMaxSize()) {
                    ScreenHeader("Диагностика", "")
                    DiagnosticsScreen()
                }
                TguPage.ACCOUNT -> Column(Modifier.fillMaxSize()) {
                    ScreenHeader("RNMD ID", "")
                    AccountScreen(onSettings = { page = TguPage.SETTINGS }, supabase = rnmdClient,
                        hasPlus = hasPlus, licenseError = licenseError,
                        onRefreshLicense = { licenseRefresh++ })
                }
                TguPage.SETTINGS -> Column(Modifier.fillMaxSize()) {
                    ScreenHeader("Настройки", "", onBack = { page = TguPage.HOME })
                    SettingsScreen(onDiagnostics = { page = TguPage.DIAGNOSTICS })
                }
            }
        }
        TguBottomBar(selected = page, onSelect = { page = it })
    }
}

@Composable
private fun TguBottomBar(selected: TguPage, onSelect: (TguPage) -> Unit) {
    Column(Modifier.fillMaxWidth().background(TguBackground).navigationBarsPadding()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(TguStroke))
        BoxWithConstraints(
            Modifier.fillMaxWidth().height(76.dp).padding(horizontal = 8.dp)
        ) {
            val itemWidth = maxWidth / 3
            val iconSize = when {
                itemWidth < 78.dp -> 16.dp
                itemWidth < 102.dp -> 18.dp
                else -> 20.dp
            }
            val labelSize = when {
                itemWidth < 78.dp -> 8.sp
                itemWidth < 88.dp -> 9.sp
                else -> 10.sp
            }
            Row(Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                TguBottomItem(Modifier.weight(1f), "power", "Главная", selected == TguPage.HOME, iconSize, labelSize) { onSelect(TguPage.HOME) }
                TguBottomItem(Modifier.weight(1f), "diagnostics", "Диагностика", selected == TguPage.DIAGNOSTICS, iconSize, labelSize) { onSelect(TguPage.DIAGNOSTICS) }
                TguBottomItem(Modifier.weight(1f), "account", "Аккаунт", selected == TguPage.ACCOUNT, iconSize, labelSize) { onSelect(TguPage.ACCOUNT) }
            }
        }
    }
}

@Composable
private fun TguBottomItem(
    modifier: Modifier,
    icon: String,
    label: String,
    selected: Boolean,
    iconSize: Dp,
    labelSize: TextUnit,
    onClick: () -> Unit,
) {
    val iconColor = if (selected) TguText else TguMuted
    Column(
        modifier = modifier.fillMaxSize().clickable(onClick = onClick).padding(top = 8.dp, bottom = 5.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Canvas(Modifier.width(iconSize).height(iconSize)) {
            val scaleX = size.width / 20f
            val scaleY = size.height / 20f
            scale(scaleX = scaleX, scaleY = scaleY, pivot = Offset.Zero) {
                val center = Offset(10f, 10f)
                val stroke = Stroke(width = 1.7f, cap = StrokeCap.Round)
                when (icon) {
                    "power" -> {
                        drawArc(
                            color = iconColor,
                            startAngle = 315f,
                            sweepAngle = 270f,
                            useCenter = false,
                            topLeft = Offset(2.5f, 2.5f),
                            size = Size(15f, 15f),
                            style = stroke,
                        )
                        drawLine(iconColor, Offset(center.x, 1f), Offset(center.x, 11f), strokeWidth = 1.8f, cap = StrokeCap.Round)
                    }
                    "catalog" -> {
                        drawLine(iconColor, Offset(2f, 5f), Offset(18f, 5f), strokeWidth = 1.7f, cap = StrokeCap.Round)
                        drawLine(iconColor, Offset(4f, 11f), Offset(16f, 11f), strokeWidth = 1.7f, cap = StrokeCap.Round)
                        drawLine(iconColor, Offset(7f, 17f), Offset(13f, 17f), strokeWidth = 1.7f, cap = StrokeCap.Round)
                    }
                    "diagnostics" -> {
                        val points = listOf(
                            Offset(1f, center.y),
                            Offset(6f, center.y),
                            Offset(9f, 5f),
                            Offset(13f, 17f),
                            Offset(16f, 8f),
                            Offset(19f, 8f),
                        )
                        points.zipWithNext().forEach { (start, end) ->
                            drawLine(iconColor, start, end, strokeWidth = 1.7f, cap = StrokeCap.Round)
                        }
                    }
                    "account" -> {
                        drawCircle(iconColor, radius = 3f, center = Offset(center.x, 6f), style = stroke)
                        drawArc(
                            color = iconColor,
                            startAngle = 180f,
                            sweepAngle = 180f,
                            useCenter = false,
                            topLeft = Offset(3f, 9f),
                            size = Size(14f, 10f),
                            style = stroke,
                        )
                    }
                }
            }
        }
        Text(
            label,
            modifier = Modifier.fillMaxWidth(),
            color = iconColor,
            fontSize = labelSize,
            lineHeight = labelSize * 1.2f,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            maxLines = 1,
            softWrap = false,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
        )
    }
}

@Composable
private fun ScreenHeader(
    title: String,
    subtitle: String,
    onBack: (() -> Unit)? = null,
    onMore: (() -> Unit)? = null,
) {
    Row(
        Modifier.fillMaxWidth().height(68.dp).background(TguBackground)
            .padding(start = if (onBack == null) 20.dp else 8.dp, end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (onBack != null) {
            Box(
                Modifier.width(44.dp).height(48.dp).clickable { onBack() },
                contentAlignment = Alignment.CenterStart,
            ) {
                Text("‹", color = TguText, fontSize = 30.sp, lineHeight = 32.sp)
            }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, color = TguText, fontSize = 22.sp, fontWeight = FontWeight.Bold, lineHeight = 26.sp)
            if (subtitle.isNotBlank()) Text(subtitle, color = TguMuted, fontSize = 8.sp, fontFamily = FontFamily.Monospace, letterSpacing = 0.5.sp)
        }
        if (onMore != null) {
            Box(
                Modifier.width(40.dp).height(48.dp).clickable { onMore.invoke() },
                contentAlignment = Alignment.CenterEnd,
            ) {
                Text("⋯", color = TguMuted, fontSize = 22.sp)
            }
        }
    }
}

@Composable
private fun TguSlidersGlyph(color: Color) {
    Canvas(Modifier.width(22.dp).height(22.dp)) {
        val strokeWidth = 1.7f
        val rows = listOf(
            Triple(3f, size.width - 3f, size.width * 0.36f),
            Triple(3f, size.width - 3f, size.width * 0.68f),
            Triple(3f, size.width - 3f, size.width * 0.48f),
        )
        rows.forEachIndexed { index, row ->
            val y = 4f + index * 7f
            drawLine(color, Offset(row.first, y), Offset(row.second, y), strokeWidth, cap = StrokeCap.Round)
            drawCircle(color, radius = 2.1f, center = Offset(row.third, y))
        }
    }
}

@Composable
private fun TguPowerGlyph(color: Color, modifier: Modifier = Modifier) {
    Canvas(modifier) {
        val diameter = minOf(size.width, size.height)
        val inset = diameter * 0.15f
        val arcDiameter = diameter - inset * 2f
        val strokeWidth = diameter * 0.065f
        val center = Offset(size.width / 2f, size.height / 2f)
        drawArc(
            color = color,
            startAngle = 315f,
            sweepAngle = 270f,
            useCenter = false,
            topLeft = Offset(center.x - arcDiameter / 2f, center.y - arcDiameter / 2f),
            size = Size(arcDiameter, arcDiameter),
            style = Stroke(width = strokeWidth, cap = StrokeCap.Round),
        )
        drawLine(
            color = color,
            start = Offset(center.x, center.y - diameter * 0.43f),
            end = Offset(center.x, center.y),
            strokeWidth = strokeWidth,
            cap = StrokeCap.Round,
        )
    }
}

@Composable
private fun HomeScreen(onSettings: () -> Unit, onDpi: (() -> Unit)?) {
    val context = LocalContext.current
    val engine by LocalProxyRuntime.state.collectAsState()
    val running = engine.status == LocalProxyStatus.RUNNING
    val busy = engine.status == LocalProxyStatus.STARTING || engine.status == LocalProxyStatus.STOPPING
    fun toggleEngine() {
        if (busy) return
        val action = if (running) LocalProxyService.ACTION_STOP else LocalProxyService.ACTION_START
        val intent = Intent(context, LocalProxyService::class.java).setAction(action)
        if (action == LocalProxyService.ACTION_START && Build.VERSION.SDK_INT >= 26) context.startForegroundService(intent)
        else context.startService(intent)
    }
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp)) {
        Row(Modifier.fillMaxWidth().height(68.dp), horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically) {
            Text("TGU", color = TguText, fontSize = 27.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace)
            Box(Modifier.width(48.dp).height(48.dp).clickable(onClick = onSettings), contentAlignment = Alignment.Center) {
                TguSlidersGlyph(TguText)
            }
        }
        Column(Modifier.weight(1f).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
            Spacer(Modifier.weight(0.75f))
            ConnectionPowerControl(status = engine.status, detail = engine.detail, onPowerClick = ::toggleEngine)
            if (engine.status == LocalProxyStatus.ERROR) {
                Text(engine.detail, color = TguMuted, fontSize = 11.sp,
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center)
            }
            Button(
                onClick = {
                    try {
                        context.startActivity(Intent(Intent.ACTION_VIEW, LocalProxySettingsStore(context.applicationContext).telegramProxyUri()))
                    } catch (e: Exception) {
                        Toast.makeText(context, "Не удалось открыть Telegram", Toast.LENGTH_LONG).show()
                    }
                },
                modifier = Modifier.widthIn(max = 300.dp).fillMaxWidth().height(48.dp),
                enabled = running, shape = RoundedCornerShape(12.dp),
                colors = ButtonDefaults.buttonColors(containerColor = TguPanelRaised, contentColor = TguText,
                    disabledContainerColor = TguPanel, disabledContentColor = TguMuted),
            ) { Text("Применить в Telegram", fontSize = 14.sp, fontWeight = FontWeight.Medium) }
            Spacer(Modifier.weight(1.25f))
            if (onDpi != null) {
                val dpi by DpiRuntime.state.collectAsState()
                SettingsOptionRow("DPI", dpi.label, "⌁", onDpi)
            }
            Spacer(Modifier.height(8.dp))
        }
    }
}

@Composable
private fun ConnectionPowerControl(
    status: LocalProxyStatus,
    detail: String,
    onPowerClick: () -> Unit,
) {
    val running = status == LocalProxyStatus.RUNNING
    val starting = status == LocalProxyStatus.STARTING
    val stopping = status == LocalProxyStatus.STOPPING
    val canToggle = !starting && !stopping
    val powerState by animateFloatAsState(targetValue = if (running) 1f else 0f, animationSpec = tween(220), label = "power")
    val hint = when {
        running -> "TGU включён"
        starting -> "Подключение..."
        stopping -> "Остановка..."
        status == LocalProxyStatus.ERROR -> "Не удалось подключиться. Повторить"
        detail.isNotBlank() && status != LocalProxyStatus.STOPPED -> detail
        else -> "Нажмите для включения"
    }

    Column(
        Modifier.fillMaxWidth().padding(bottom = 20.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Card(
            modifier = Modifier.width(108.dp).height(108.dp)
                .clickable(enabled = canToggle, onClick = onPowerClick),
            shape = RoundedCornerShape(100.dp),
            colors = CardDefaults.cardColors(containerColor = lerp(TguPanelRaised, TguText, powerState)),
        ) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                TguPowerGlyph(lerp(TguText, TguBackground, powerState), Modifier.width(40.dp).height(40.dp))
            }
        }
        Text(
            hint,
            color = if (running) TguText else TguMuted,
            fontSize = 16.sp,
            fontWeight = FontWeight.Medium,
            lineHeight = 21.sp,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
            maxLines = 2,
        )
    }
}

@Composable
private fun AccountScreen(
    onSettings: () -> Unit,
    supabase: SupabaseClient,
    hasPlus: Boolean?,
    licenseError: Boolean,
    onRefreshLicense: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val authStatus by supabase.auth.sessionStatus.collectAsState()
    val session = (authStatus as? SessionStatus.Authenticated)?.session
    val repository = remember { RnmdAccountRepository(context.applicationContext) }
    val currentDeviceKey = remember { repository.getOrCreateDeviceKey() }

    var snapshot by remember(session?.user?.id) { mutableStateOf<RnmdAccountSnapshot?>(null) }
    var loading by remember { mutableStateOf(false) }
    var loginBusy by remember { mutableStateOf(false) }
    var busyDeviceId by remember { mutableStateOf<String?>(null) }
    var pendingRevokeDevice by remember { mutableStateOf<com.rnmd.tgu.account.RnmdDevice?>(null) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var appLinkTrouble by remember { mutableStateOf(false) }
    var refreshCounter by remember { mutableStateOf(0) }

    LaunchedEffect(session?.accessToken, session?.user?.id, refreshCounter, hasPlus != null) {
        val currentSession = session
        val userId = currentSession?.user?.id
        if (currentSession == null || userId.isNullOrBlank()) {
            snapshot = null
            loading = authStatus is SessionStatus.Initializing
            return@LaunchedEffect
        }

        // Wait for root session registration/entitlement verification before reading RLS-protected data.
        if (hasPlus == null) {
            loading = false
            return@LaunchedEffect
        }
        loading = true
        errorMessage = null
        try {
            snapshot = withContext(Dispatchers.IO) {
                repository.loadAccount(currentSession.accessToken, userId)
            }
        } catch (e: kotlinx.coroutines.CancellationException) { throw e }
          catch (_: Exception) {
            errorMessage = "Не удалось загрузить аккаунт. Проверь подключение и попробуй обновить данные."
        } finally {
            loading = false
        }
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        when {
            authStatus is SessionStatus.Initializing && session == null -> {
                AccountPanel {
                    Text("RNMD ID", color = TguText, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                    Text("Проверяем сохранённую сессию…", color = TguMuted, fontSize = 11.sp)
                }
            }

            session == null -> {
                AccountPanel {
                    Text("RNMD ID", color = TguText, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Единая учётная запись экосистемы RNMDTEAM. Она объединяет данные профиля, подключённые устройства, покупки и лицензии в одном месте. Вход выполняется через Telegram. Регистрация необязательна — основные функции TGU доступны без аккаунта.",
                        color = TguMuted,
                        fontSize = 11.sp,
                        lineHeight = 16.sp,
                    )
                    if (authStatus is SessionStatus.RefreshFailure) {
                        Text("Сессия истекла или не обновилась. Войди снова.", color = TguMuted, fontSize = 10.sp)
                    }
                    if (licenseError) {
                    AccountPanel {
                        Text("Проверка лицензии недоступна", color = TguText, fontSize = 12.sp)
                        TextButton(onClick = onRefreshLicense) { Text("ПОВТОРИТЬ", color = TguText) }
                    }
                }
                errorMessage?.let { Text(it, color = TguRed, fontSize = 10.sp, lineHeight = 15.sp) }
                    if (appLinkTrouble) {
                        OutlinedButton(
                            onClick = {
                                try {
                                    TelegramNativeLogin.openAppLinkSettings(context)
                                } catch (_: Exception) {
                                    errorMessage = "Открой Настройки Android → TGU → Открывать по умолчанию."
                                }
                            },
                            modifier = Modifier.fillMaxWidth().height(44.dp),
                        ) {
                            Text("НАСТРОИТЬ ССЫЛКИ TGU", fontSize = 10.sp)
                        }
                    }
                    Button(
                        onClick = {
                            scope.launch {
                                loginBusy = true
                                errorMessage = null
                                appLinkTrouble = false
                                try {
                                    TelegramNativeLogin.start(context)
                                } catch (exception: TelegramNativeLogin.AppLinkUnavailableException) {
                                    appLinkTrouble = true
                                    errorMessage = exception.message
                                } catch (exception: Exception) {
                                    errorMessage = exception.message ?: "Не удалось открыть нативный вход Telegram."
                                } finally {
                                    loginBusy = false
                                }
                            }
                        },
                        enabled = !loginBusy,
                        modifier = Modifier.fillMaxWidth().height(48.dp),
                        shape = RoundedCornerShape(11.dp),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = TguText,
                            contentColor = TguBackground,
                            disabledContainerColor = TguPanelRaised,
                            disabledContentColor = TguMuted,
                        ),
                    ) {
                        Text(
                            if (loginBusy) "ОТКРЫВАЕМ TELEGRAM…" else "ПРОДОЛЖИТЬ С TELEGRAM",
                            fontSize = 10.sp,
                            fontWeight = FontWeight.Bold,
                        )
                    }
                    Text(
                        "Подтверждение проходит в приложении Telegram. Внешний браузер не используется.",
                        color = TguMuted,
                        fontSize = 9.sp,
                        lineHeight = 14.sp,
                    )
                }
            }

            else -> {
                val profile = snapshot?.profile
                val displayName = profile?.displayName
                    ?: profile?.telegramUsername
                    ?: session.user?.userMetadata?.get("name")?.toString()?.trim('"')
                    ?: "Пользователь RNMD"
                val username = profile?.telegramUsername?.let { "@$it" } ?: "Telegram username не указан"
                val shortId = session.user?.id?.take(8)?.uppercase() ?: "—"
                val licenseLabel = when (hasPlus) {
                    true -> "TGU+"
                    false -> "FREE"
                    null -> if (licenseError) "НЕТ СВЯЗИ" else "ПРОВЕРКА…"
                }

                AccountPanel {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text("АККАУНТ RNMD ID", color = TguMuted, fontSize = 9.sp, fontWeight = FontWeight.Bold)
                            Text(displayName, color = TguText, fontSize = 18.sp, fontWeight = FontWeight.SemiBold)
                            Text(username, color = TguMuted, fontSize = 11.sp)
                        }
                        Text(licenseLabel, color = TguText, fontSize = 10.sp, fontWeight = FontWeight.Bold)
                    }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(TguStroke))
                    Text("RNMD ID", color = TguMuted, fontSize = 9.sp)
                    Text(shortId, color = TguText, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                    Text(
                        when (hasPlus) {
                            true -> "Лицензия TGU+ активна."
                            false -> "К аккаунту привязан TGU Free. DPI доступен с активной лицензией TGU+."
                            null -> if (licenseError) "Не удалось подтвердить лицензию. Повторяем проверку." else "Проверяем лицензию RNMD ID…"
                        },
                        color = TguMuted,
                        fontSize = 10.sp,
                        lineHeight = 15.sp,
                    )
                }

                if (loading) {
                    AccountPanel {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Text("Загружаем данные аккаунта…", color = TguMuted, fontSize = 11.sp)
                        }
                    }
                }

                errorMessage?.let {
                    AccountPanel {
                        Text("Не удалось синхронизировать RNMD ID", color = TguText, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                        Text(it, color = TguMuted, fontSize = 10.sp)
                        OutlinedButton(
                            onClick = { onRefreshLicense(); refreshCounter += 1 },
                            modifier = Modifier.fillMaxWidth(),
                            shape = RoundedCornerShape(10.dp),
                        ) {
                            Text("ПОВТОРИТЬ", fontSize = 10.sp)
                        }
                    }
                }

                AccountPanel {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Устройства", Modifier.weight(1f), color = TguText, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        Text((snapshot?.devices?.size ?: 0).toString(), color = TguMuted, fontSize = 11.sp)
                    }
                    if (snapshot?.devices.isNullOrEmpty()) {
                        Text("Список устройств пока пуст.", color = TguMuted, fontSize = 10.sp)
                    } else {
                        snapshot?.devices?.forEach { device ->
                            Row(
                                Modifier.fillMaxWidth().padding(vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                                    Text(device.name, color = TguText, fontSize = 11.sp, fontWeight = FontWeight.Medium)
                                    Text(
                                        device.platform.uppercase() + " · " + formatAccountDate(device.lastSeenAt),
                                        color = TguMuted,
                                        fontSize = 9.sp,
                                    )
                                }
                                if (device.deviceKey == currentDeviceKey) {
                                    Text(
                                        "ЭТО УСТРОЙСТВО",
                                        color = TguMuted,
                                        fontSize = 8.sp,
                                        fontWeight = FontWeight.Bold,
                                    )
                                } else {
                                    OutlinedButton(
                                        onClick = { pendingRevokeDevice = device },
                                        enabled = busyDeviceId == null,
                                        shape = RoundedCornerShape(9.dp),
                                    ) {
                                        Text(
                                            if (busyDeviceId == device.id) "…" else "Отозвать",
                                            fontSize = 9.sp,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                AccountPanel {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Покупки", Modifier.weight(1f), color = TguText, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                        Text((snapshot?.orders?.size ?: 0).toString(), color = TguMuted, fontSize = 11.sp)
                    }
                    if (snapshot?.orders.isNullOrEmpty()) {
                        Text("Покупок пока нет.", color = TguMuted, fontSize = 10.sp)
                    } else {
                        snapshot?.orders?.forEach { order ->
                            Row(
                                Modifier.fillMaxWidth().padding(vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text(order.productCode, color = TguText, fontSize = 10.sp, fontWeight = FontWeight.Medium)
                                    Text(formatAccountDate(order.createdAt), color = TguMuted, fontSize = 9.sp)
                                }
                                Text(
                                    (order.amountMinor / 100.0).toString() + " " + order.currency + " · " + accountOrderStatus(order.status),
                                    color = TguMuted,
                                    fontSize = 9.sp,
                                )
                            }
                        }
                    }
                }

                OutlinedButton(
                    onClick = {
                        scope.launch {
                            try {
                                supabase.auth.signOut()
                                snapshot = null
                                errorMessage = null
                            } catch (_: Exception) {
                                errorMessage = "Не удалось завершить сессию. Попробуй ещё раз."
                            }
                        }
                    },
                    modifier = Modifier.fillMaxWidth().height(46.dp),
                    shape = RoundedCornerShape(11.dp),
                ) {
                    Text("ВЫЙТИ ИЗ RNMD ID", fontSize = 10.sp, fontWeight = FontWeight.Bold)
                }
            }
        }

        AccountPanel {
            Row(
                Modifier.fillMaxWidth().height(44.dp).clickable(onClick = onSettings),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TguSlidersGlyph(TguMuted)
                Text("Настройки приложения", Modifier.weight(1f).padding(start = 12.dp), color = TguText, fontSize = 12.sp)
                Text("›", color = TguMuted, fontSize = 22.sp)
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(TguStroke))
            Row(
                Modifier.fillMaxWidth().height(48.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("О приложении", Modifier.weight(1f), color = TguText, fontSize = 12.sp)
                Text("TGU ${BuildConfig.VERSION_NAME} · RNMDTEAM", color = TguMuted, fontSize = 9.sp)
            }
        }
    }

    pendingRevokeDevice?.let { device ->
        AlertDialog(
            onDismissRequest = {
                if (busyDeviceId == null) pendingRevokeDevice = null
            },
            title = { Text("Отозвать устройство?") },
            text = {
                Text(
                    "Устройство «${device.name}» будет отключено от RNMD ID. Его серверная сессия будет удалена, а доступ к профилю, покупкам и лицензиям заблокирован. Для повторного входа потребуется авторизация через Telegram."
                )
            },
            confirmButton = {
                TextButton(
                    enabled = busyDeviceId == null,
                    onClick = {
                        scope.launch {
                            val accessToken = session?.accessToken
                            if (accessToken.isNullOrBlank()) {
                                pendingRevokeDevice = null
                                return@launch
                            }
                            busyDeviceId = device.id
                            errorMessage = null
                            try {
                                val revoked = withContext(Dispatchers.IO) {
                                    repository.revokeDevice(accessToken, device.id)
                                }
                                if (!revoked) {
                                    throw IllegalStateException("Сессия устройства уже отсутствует.")
                                }
                                pendingRevokeDevice = null
                                refreshCounter += 1
                            } catch (_: Exception) {
                                errorMessage = "Не удалось отозвать устройство. Обнови список и попробуй ещё раз."
                            } finally {
                                busyDeviceId = null
                            }
                        }
                    },
                ) {
                    Text(if (busyDeviceId == device.id) "ОТЗЫВ…" else "ОТЗВАТЬ")
                }
            },
            dismissButton = {
                TextButton(
                    enabled = busyDeviceId == null,
                    onClick = { pendingRevokeDevice = null },
                ) {
                    Text("ОТМЕНА")
                }
            },
        )
    }
}

@Composable
private fun AccountPanel(content: @Composable ColumnScope.() -> Unit) {
    Card(
        Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(14.dp),
        colors = CardDefaults.cardColors(containerColor = TguPanel),
        border = BorderStroke(1.dp, TguStroke),
    ) {
        Column(
            Modifier.fillMaxWidth().padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(9.dp),
            content = content,
        )
    }
}

private fun formatAccountDate(value: String): String {
    if (value.isBlank()) return "—"
    return runCatching {
        DateTimeFormatter.ofPattern("dd.MM.yyyy HH:mm")
            .withZone(ZoneId.systemDefault())
            .format(Instant.parse(value))
    }.getOrDefault(value)
}

private fun accountOrderStatus(value: String): String = when (value) {
    "pending" -> "ожидает"
    "paid" -> "оплачено"
    "cancelled" -> "отменён"
    "refunded" -> "возврат"
    "expired" -> "истёк"
    "failed" -> "ошибка"
    else -> value
}


@Composable
private fun SettingsScreen(onDiagnostics: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SettingsOptionRow("Диагностика", "Проверка соединения", "⌁", onDiagnostics)
        Box(Modifier.fillMaxWidth().height(1.dp).background(TguStroke))
        SettingsOptionRow("О приложении", "TGU ${BuildConfig.VERSION_NAME} · RNMDTEAM", "ⓘ", null)
    }
}

@Composable
private fun SettingsOptionRow(
    title: String,
    subtitle: String,
    symbol: String,
    onClick: (() -> Unit)?,
) {
    Row(
        Modifier.fillMaxWidth().height(59.dp)
            .clickable(enabled = onClick != null) { onClick?.invoke() },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(symbol, color = TguMuted, fontSize = 20.sp)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, color = TguText, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            Text(subtitle, color = TguMuted, fontSize = 9.sp)
        }
        if (onClick != null) Text("›", color = TguMuted, fontSize = 22.sp)
    }
}


@Composable
private fun DiagnosticsScreen() {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var report by remember { mutableStateOf<NetworkReport?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val engine by LocalProxyRuntime.state.collectAsState()
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("Telegram → TGU → Telegram DC", color = TguText, fontSize = 13.sp)
        DiagnosticMetricRow("Локальный сервис", engine.status.name)
        Button(onClick = {
            loading = true
            error = null
            scope.launch {
                try { report = withContext(Dispatchers.IO) { NetworkDiagnostics(context).inspect() } }
                catch (e: kotlinx.coroutines.CancellationException) { throw e }
                catch (e: Exception) { error = e.javaClass.simpleName }
                finally { loading = false }
            }
        }, enabled = !loading, modifier = Modifier.fillMaxWidth().height(52.dp),
            colors = ButtonDefaults.buttonColors(containerColor = TguText, contentColor = TguBackground)) {
            Text(if (loading) "Проверка…" else "Проверить сеть")
        }
        error?.let { Text(it, color = TguRed, fontSize = 12.sp) }
        report?.let { snapshot ->
            DiagnosticMetricRow("Сеть", snapshot.transport)
            DiagnosticMetricRow("Telegram TLS", "${snapshot.telegramTlsReachableCount}/${snapshot.telegramChecks.size}")
            DiagnosticMetricRow("Telegram DC TCP", "${snapshot.dcChecks.count { it.reachable }}/${snapshot.dcChecks.size}")
            snapshot.checks.forEach { check ->
                DiagnosticEndpointCard(check.host, check.tcp443Reachable, check.tlsHandshakeSucceeded, check.detail)
            }
            snapshot.dcChecks.forEach { check ->
                DiagnosticRouteRow("${check.dcLabel} · ${check.address}:${check.port}", check.reachable, "${check.elapsedMs} мс · ${check.detail}")
            }
            Text("Доступность TCP/TLS не подтверждает вход в Telegram.", color = TguMuted, fontSize = 10.sp)
        }
    }
}

@Composable
private fun DiagnosticRouteRow(title: String, success: Boolean?, subtitle: String) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(9.dp)) {
        Text(
            when (success) { true -> "✓"; false -> "⊗"; null -> "○" },
            color = when (success) { true -> TguGreen; false -> TguRed; null -> TguMuted },
            fontSize = 16.sp,
        )
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, color = TguText, fontSize = 11.sp)
            Text(subtitle, color = TguMuted, fontSize = 9.sp)
        }
    }
}

@Composable
private fun DiagnosticMetricRow(label: String, value: String) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
        Text(label, modifier = Modifier.weight(1f), color = TguMuted, fontSize = 10.sp)
        Text(value, color = TguText, fontSize = 10.sp, fontFamily = FontFamily.Monospace)
    }
}
@Composable
private fun DiagnosticEndpointCard(host: String, tcp: Boolean, tls: Boolean, detail: String) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(containerColor = TguPanel),
        border = BorderStroke(1.dp, TguStroke),
        shape = RoundedCornerShape(9.dp),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                Text(host, color = TguText, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Text(
                    if (tcp && tls) "TCP + TLS OK" else if (tcp) "TCP ONLY" else "FAILED",
                    color = if (tcp && tls) TguGreen else if (tcp) TguAmber else TguRed,
                    fontSize = 8.sp, fontWeight = FontWeight.Bold,
                )
            }
            Text(detail, color = TguMuted, fontSize = 9.sp, lineHeight = 13.sp)
        }
    }
}

@Composable
private fun SectionLabel(text: String) {
    Text(text, color = TguMuted, fontSize = 9.sp, fontWeight = FontWeight.Bold, letterSpacing = 1.sp)
}

@Composable
private fun StatusPill(text: String, color: Color) {
    Surface(color = color.copy(alpha = 0.13f), shape = RoundedCornerShape(6.dp)) {
        Text(text, modifier = Modifier.padding(horizontal = 8.dp, vertical = 5.dp), color = color, fontSize = 8.sp, fontWeight = FontWeight.Bold, letterSpacing = 0.5.sp)
    }
}

@Composable
private fun MetricChip(label: String, value: String) {
    Surface(color = TguPanelRaised, shape = RoundedCornerShape(6.dp)) {
        Column(Modifier.padding(horizontal = 8.dp, vertical = 6.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(label, color = TguMuted, fontSize = 7.sp, fontWeight = FontWeight.Bold)
            Text(value, color = TguText, fontSize = 9.sp, fontWeight = FontWeight.SemiBold, fontFamily = FontFamily.Monospace)
        }
    }
}

@Composable
private fun InfoCard(title: String, body: String) {
    Card(
        modifier = Modifier.fillMaxWidth(),
        colors = CardDefaults.cardColors(containerColor = TguPanel),
        border = BorderStroke(1.dp, TguStroke),
        shape = RoundedCornerShape(10.dp),
    ) {
        Column(Modifier.padding(13.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
            Text(title, color = TguText, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            Text(body, color = TguMuted, fontSize = 10.sp, lineHeight = 15.sp)
        }
    }
}
