package com.musiccli.android

import com.musiccli.android.playback.AudioFormatInfo
import org.junit.Assert.*
import org.junit.Test

class AudioFormatInfoTest {
    @Test fun formatsCodecAndActualAudioValues() {
        val info = AudioFormatInfo("FLAC", 987_500, 44_100, 24, 2)
        assertEquals("FLAC · 987.5 кбит/с · 44.1 кГц · 24 бит · 2 кан.", info.badge())
        assertEquals("48 кГц", AudioFormatInfo(sampleRate = 48_000).sampleRateText)
        assertEquals("800 Гц", AudioFormatInfo(sampleRate = 800).sampleRateText)
        assertEquals("Opus", AudioFormatInfo.codecName("audio/opus"))
        assertEquals("AAC", AudioFormatInfo.codecName("audio/mp4a-latm"))
    }

    @Test fun mergesOnlyMissingFieldsAndSkipsUnknownValues() {
        val actual = AudioFormatInfo("AAC", 192_000, 48_000, channels = 2)
        val file = AudioFormatInfo(codec = "PCM", bitrate = 5000, sampleRate = 8000, bitDepth = 16, filename = "some.m4a")
        val merged = actual.withFile(file)
        assertEquals("AAC · 192 кбит/с · 48 кГц · 16 бит · 2 кан.", merged.badge())
        assertEquals("some.m4a", merged.filename)
        assertEquals("", AudioFormatInfo(bitrate = -1, sampleRate = 0, bitDepth = -1, channels = 0).badge())
    }
}
