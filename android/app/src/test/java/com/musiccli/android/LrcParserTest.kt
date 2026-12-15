package com.musiccli.android

import com.musiccli.android.lyrics.LrcParser
import com.musiccli.android.lyrics.LyricLine
import org.junit.Assert.*
import org.junit.Test

class LrcParserTest {
    @Test fun sortsAndOffsetsMultipleTimingTags() {
        val lyrics = LrcParser.parse("\uFEFF[ar:Artist]\n[offset:-250]\n[00:04.0][00:01.250]A\n[00:02.03]B\n[00:05] ")
        assertTrue(lyrics.synced)
        assertEquals(listOf(LyricLine("A", 1000), LyricLine("B", 1780), LyricLine("A", 3750),
            LyricLine("", 4750)), lyrics.lines)
        assertEquals(-1, lyrics.activeIndex(99))
        assertEquals(0, lyrics.activeIndex(1000))
        assertEquals(2, lyrics.activeIndex(4000))
        assertEquals(3, lyrics.activeIndex(9000))
    }

    @Test fun preservesPlainLyricsWithoutFakeTimes() {
        val lyrics = LrcParser.parse("[ti:Song]\nOne\n\nTwo")
        assertFalse(lyrics.synced)
        assertEquals(listOf(LyricLine("One"), LyricLine(""), LyricLine("Two")), lyrics.lines)
        assertEquals(-1, lyrics.activeIndex(99_000))
        assertTrue(LrcParser.parse("[ar:Artist]").lines.isEmpty())
    }

    @Test fun acceptsNoFractionAndRemovesEnhancedMarkers() {
        assertEquals(listOf(LyricLine("Hi there", 60000)), LrcParser.parse("[01:00]<01:00.01>Hi <01:00.30>there").lines)
        assertEquals(0L, LrcParser.parse("[offset:-900]\n[00:00.10]A").lines[0].timestampMs)
    }
}
