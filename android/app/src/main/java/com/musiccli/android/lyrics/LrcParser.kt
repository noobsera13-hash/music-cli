package com.musiccli.android.lyrics

internal data class LyricLine(val text: String, val timestampMs: Long? = null)

internal data class Lyrics(val lines: List<LyricLine>) {
    val synced get() = lines.isNotEmpty() && lines.all { it.timestampMs != null }

    fun activeIndex(positionMs: Long): Int {
        if (!synced) return -1
        var lower = 0
        var upper = lines.size
        while (lower < upper) {
            val middle = (lower + upper) / 2
            if (lines[middle].timestampMs!! <= positionMs) lower = middle + 1 else upper = middle
        }
        return lower - 1
    }
}

/** Line timing follows LRC timestamps. Plain text keeps its original line order. */
internal object LrcParser {
    private val timestamp = Regex("""\[(\d{1,4}):([0-5]\d)(?:[.:](\d{1,3}))?]""")
    private val headers = Regex("""^\s*\[(?:ar|al|ti|au|by|re|ve|length|offset):.*]\s*$""", RegexOption.IGNORE_CASE)
    private val offset = Regex("""(?im)^\[offset:\s*([+-]?\d+)]""")
    private val inlineTime = Regex("""<\d{1,4}:[0-5]\d(?:[.:]\d{1,3})?>""")

    fun parse(raw: String): Lyrics {
        val text = raw.removePrefix("\uFEFF")
        val shift = offset.find(text)?.groupValues?.get(1)?.toLongOrNull()?.coerceIn(-3_600_000, 3_600_000) ?: 0L
        val timed = text.lineSequence().flatMap { row ->
            val tags = timestamp.findAll(row).toList()
            val words = inlineTime.replace(timestamp.replace(row, ""), "").trim()
            tags.asSequence().map {
                val (minutes, seconds, fraction) = it.destructured
                val time = minutes.toLong() * 60_000L + seconds.toLong() * 1000L + fraction.padEnd(3, '0').toLong()
                LyricLine(words, (time + shift).coerceAtLeast(0))
            }
        }.sortedBy { it.timestampMs }.toList()
        return if (timed.isNotEmpty()) Lyrics(timed) else plain(text)
    }

    fun plain(raw: String) = Lyrics(raw.removePrefix("\uFEFF").trim().lines()
        .filterNot(headers::matches).map { LyricLine(it.trim()) }.takeUnless { lines -> lines.all { it.text.isBlank() } }.orEmpty())
}
