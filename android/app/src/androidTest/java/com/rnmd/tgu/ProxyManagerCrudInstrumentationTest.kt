package com.rnmd.tgu

import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ProxyManagerCrudInstrumentationTest {
    @get:Rule
    val composeRule = createAndroidComposeRule<MainActivity>()

    @Test
    fun legacyProxyManagerIsNotExposedInDirectOnlyUi() {
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Каталог").assertDoesNotExist()
        composeRule.onNode(hasText("Аккаунт") and hasClickAction()).performClick()
        composeRule.onNodeWithText("Настройки приложения").performClick()
        composeRule.waitForIdle()
        composeRule.onNodeWithText("Менеджер proxy", substring = true).assertDoesNotExist()
        composeRule.onNodeWithText("Мониторинг и автосмена", substring = true).assertDoesNotExist()
        composeRule.onNodeWithText("+ ДОБАВИТЬ PROXY").assertDoesNotExist()
    }
}
