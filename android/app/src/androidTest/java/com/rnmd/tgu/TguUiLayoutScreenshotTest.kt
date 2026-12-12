package com.rnmd.tgu

import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import android.graphics.Bitmap
import android.util.Base64
import android.util.Log
import java.io.ByteArrayOutputStream
import com.rnmd.tgu.proxy.LocalProxyRuntime
import com.rnmd.tgu.proxy.LocalProxySettingsStore
import com.rnmd.tgu.proxy.LocalProxyStatus
import com.rnmd.tgu.proxy.ProxyProfile
import com.rnmd.tgu.proxy.ProxyProfileStore
import com.rnmd.tgu.proxy.ProxyType
import kotlin.math.abs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class TguUiLayoutScreenshotTest {
    @get:Rule
    val composeRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun localProxySecretAndRestorePreferenceSurviveStoreRecreation() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val store = LocalProxySettingsStore(context)
        val previousRestoreState = store.shouldRestoreAfterUpdate()
        try {
            val secretBefore = store.telegramProxyUri().getQueryParameter("secret")
            store.setRestoreAfterUpdate(true)

            val reopenedStore = LocalProxySettingsStore(context)
            assertTrue(reopenedStore.shouldRestoreAfterUpdate())
            assertEquals(secretBefore, reopenedStore.telegramProxyUri().getQueryParameter("secret"))
        } finally {
            store.setRestoreAfterUpdate(previousRestoreState)
        }
    }

    @Test
    fun bottomNavigationIsCenteredAndPrimaryScreensRender() {
        composeRule.waitForIdle()
        assertBottomNavigationCenters()
        assertNoDemoData()
        composeRule.onNodeWithText("Применить в Telegram").assertExists()
        composeRule.onNodeWithText("Нажмите для включения").assertExists()
        composeRule.onNodeWithText("Нажмите ⏻ для включения").assertDoesNotExist()
        captureScreenshot("01-home")

        composeRule.runOnIdle {
            LocalProxyRuntime.publish(LocalProxyStatus.RUNNING, "Test-only running state")
        }
        composeRule.waitForIdle()
        composeRule.onNodeWithText("TGU включён").assertExists()
        captureScreenshot("01-home-service-on")
        composeRule.runOnIdle {
            LocalProxyRuntime.publish(LocalProxyStatus.STOPPED, "Test-only stopped state")
        }
        composeRule.waitForIdle()

        composeRule.onNodeWithText("Каталог").assertDoesNotExist()

        clickBottomItem("Диагностика")
        assertNoDemoData()
        composeRule.onNodeWithText("Применить в Telegram").assertDoesNotExist()
        captureScreenshot("03-diagnostics")

        clickBottomItem("Аккаунт")
        assertNoDemoData()
        composeRule.onNodeWithText("Применить в Telegram").assertDoesNotExist()
        composeRule.waitUntil(10_000) {
            composeRule.onAllNodesWithText(
                "Единая учётная запись экосистемы RNMDTEAM",
                substring = true,
            ).fetchSemanticsNodes().isNotEmpty()
        }
        composeRule.onNodeWithText("ПРОДОЛЖИТЬ С TELEGRAM").assertExists()
        composeRule.onNodeWithText("TGU Free", substring = true).assertExists()
        captureScreenshot("04-account")

        composeRule.onNodeWithText("Настройки приложения").performClick()
        composeRule.waitForIdle()
        captureScreenshot("05-settings")

        composeRule.onNodeWithText("Мониторинг и автосмена").assertDoesNotExist()
        composeRule.onNodeWithText("Менеджер proxy").assertDoesNotExist()
        clickBottomItem("Главная")
        composeRule.onNodeWithText("Применить в Telegram").assertExists()
    }

    private fun assertNoDemoData() {
        listOf(
            "Демонстрационные данные",
            "192.0.2.18:443",
            "198.51.100.24:1080",
            "203.0.113.42:443",
            "203.0.113.250",
            "@username",
        ).forEach { sample ->
            composeRule.onNodeWithText(sample, substring = true).assertDoesNotExist()
        }
    }

    private fun assertBottomNavigationCenters() {
        val rootWidth = composeRule.onRoot().fetchSemanticsNode().boundsInRoot.width
        val labels = listOf("Главная", "Диагностика", "Аккаунт")
        val expectedFractions = listOf(1f / 6f, 0.5f, 5f / 6f)

        labels.forEachIndexed { index, label ->
            val bounds = composeRule.onNodeWithText(label, useUnmergedTree = true)
                .fetchSemanticsNode().boundsInRoot
            val actualFraction = bounds.center.x / rootWidth
            assertTrue(
                "Bottom item '$label' center is shifted: actual=$actualFraction expected=${expectedFractions[index]}",
                abs(actualFraction - expectedFractions[index]) < 0.045f,
            )
        }
    }

    private fun clickBottomItem(label: String) {
        composeRule.onNode(hasText(label, substring = true) and hasClickAction()).performClick()
        composeRule.waitForIdle()
    }

    private fun captureScreenshot(name: String) {
        composeRule.waitForIdle()
        require(name.matches(Regex("^[A-Za-z0-9_-]+$"))) { "Invalid screenshot name." }

                                                                                  
                                                                                       
        val bitmap = requireNotNull(
            InstrumentationRegistry.getInstrumentation().uiAutomation.takeScreenshot()
        ) { "UiAutomation could not capture screenshot '$name'." }

        try {
            val buffer = ByteArrayOutputStream()
            check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, buffer)) {
                "Android could not encode screenshot '$name' as PNG."
            }
            val png = buffer.toByteArray()
            val encoded = Base64.encodeToString(png, Base64.NO_WRAP)
            val chunks = encoded.chunked(LOG_CHUNK_CHARS)
            chunks.forEachIndexed { index, chunk ->
                Log.i(
                    SCREENSHOT_TAG,
                    "TGU_SCREENSHOT|$name|${index + 1}|${chunks.size}|$chunk",
                )
            }
            Log.i(
                SCREENSHOT_TAG,
                "TGU_SCREENSHOT_DONE|$name|${bitmap.width}|${bitmap.height}|${png.size}",
            )
        } finally {
            bitmap.recycle()
        }
    }

    private companion object {
        const val SCREENSHOT_TAG = "TGU-UI-SCREENSHOT"
        const val LOG_CHUNK_CHARS = 2_000
    }
}
