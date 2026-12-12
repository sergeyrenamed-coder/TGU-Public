package com.rnmd.tgu.dpi

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

internal data class DpiStatus(val label: String = "Выключен", val active: Boolean = false, val busy: Boolean = false, val detail: String = "")
internal object DpiRuntime {
    private val mutable = MutableStateFlow(DpiStatus())
    val state = mutable.asStateFlow()
    fun set(status: DpiStatus) { mutable.value = status }
    val apps = linkedMapOf("com.google.android.youtube" to "YouTube", "com.discord" to "Discord",
        "com.android.chrome" to "Chrome", "org.mozilla.firefox" to "Firefox")
}
