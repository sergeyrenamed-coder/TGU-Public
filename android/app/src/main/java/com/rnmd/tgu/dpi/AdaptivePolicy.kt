package com.rnmd.tgu.dpi

/** Bounded, service-group policy; no TLS decryption, no request replay. */
internal class AdaptivePolicy(
    private val restore: (String) -> Int? = { null },
    private val persist: (String, Int) -> Unit = { _, _ -> },
    private val forget: (String) -> Unit = {},
    private val initialMediaMode: Int? = null,
    private val stableMicro: Boolean = false
) {
    data class Trial(val group: String, val mode: Int, val generation: Long, val threshold: Long)
    private data class State(
        val modes: List<Int>, var index: Int, var generation: Long = 0,
        var failures: Int = 0, var trials: Int = 0, var confirmed: Boolean = false,
        var hinted: Boolean = false
    )
    private val states = linkedMapOf<String, State>()
    private fun group(host: String?): String? {
        val h = host?.lowercase(java.util.Locale.ROOT)?.trimEnd('.') ?: return null
        fun under(d: String) = h == d || h.endsWith(".$d")
        return when {
            under("googlevideo.com") -> "media"
            under("youtube.com") || under("youtubei.googleapis.com") || under("ytimg.com") ||
                under("youtu.be") || under("youtube-nocookie.com") -> "youtube"
            under("discord.com") || under("discord.gg") || under("discordapp.com") ||
                under("discordapp.net") || under("discord.media") -> "discord"
            else -> null
        }
    }
    private fun create(group: String): State {
        val mediaModes = listOf(104, 105, 106, 102, 103, 101, 0)
        val modes = if (stableMicro) {
            if (group == "media") listOf(316, 315, 317, 318) else listOf(104)
        } else if (group == "media") {
            if (initialMediaMode != null && initialMediaMode in mediaModes)
                listOf(initialMediaMode) + mediaModes.filter { it != initialMediaMode }
            else mediaModes
        } else listOf(104, 102, 103, 101, 0)
        val remembered = restore(group)
        val idx = modes.indexOf(remembered).coerceAtLeast(0)
        return State(modes, idx, confirmed = remembered != null && remembered in modes)
    }
    private fun advance(group: String, s: State) {
        s.index = (s.index + 1) % s.modes.size
        s.generation++
        s.failures = 0
        s.trials = 0
        s.confirmed = false
        s.hinted = false
        forget(group)
    }
    @Synchronized fun choose(host: String?): Trial? {
        val group = group(host) ?: return null
        val s = states.getOrPut(group) { create(group) }
        // Explore media in small batches until substantial downstream bytes are observed.
        if (!stableMicro && group == "media" && !s.confirmed && s.trials >= if (s.hinted) 8 else 3) advance(group, s)
        s.trials++
        return Trial(group, s.modes[s.index], s.generation, if (group == "media") 262144L else 8192L)
    }
    // TLS-only evidence is provisional: do not persist or mark a video transfer as confirmed.
    @Synchronized fun preferMediaFromProbe(mode: Int): Boolean {
        if (stableMicro) return false
        val s = states.getOrPut("media") { create("media") }
        if (s.confirmed || mode !in s.modes) return false
        s.index = s.modes.indexOf(mode)
        s.generation++
        s.failures = 0
        s.trials = 0
        s.hinted = true
        return true
    }
    @Synchronized fun success(t: Trial) {
        val s = states[t.group] ?: return
        if (s.generation != t.generation || s.modes[s.index] != t.mode) {
            // A media request can finish after the next exploratory batch starts.
            // Accept strong positive evidence from an older batch only if no winner exists.
            if (t.group != "media" || s.confirmed || t.mode !in s.modes) return
            s.index = s.modes.indexOf(t.mode)
            s.generation++
            s.trials = 0
        }
        s.failures = 0
        if (!s.confirmed) {
            s.confirmed = true
            persist(t.group, t.mode)
        }
    }
    @Synchronized fun failure(t: Trial) {
        val s = states[t.group] ?: return
        if (s.generation != t.generation || s.modes[s.index] != t.mode) return
        s.failures++
        if (s.modes.size > 1 && s.failures >= if (s.hinted) 4 else 2) advance(t.group, s)
    }
    @Synchronized fun summary(): String = if (states.isEmpty()) "ожидание TLS" else states.entries.joinToString(" | ") { (g, s) ->
        val mode = when (s.modes[s.index]) {
            104 -> "Combined"; 105 -> "Media TCP"; 106 -> "Media TLS"
            102 -> "TCP SNI"; 103 -> "TLS SNI"; 101 -> "TCP 1"
            315 -> "TLS Micro 2 B"; 316 -> "TLS Micro 4 B"; 317 -> "TLS Micro 8 B"; 318 -> "TLS Micro 16 B"
            else -> "Control"
        }
        "$g: $mode" + if (s.confirmed) " ✓" else if (s.hinted) " TLS hint (~${s.trials})" else " (~${s.trials})"
    }
}
