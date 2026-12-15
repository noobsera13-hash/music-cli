package com.musiccli.android.playback

import java.math.BigDecimal

internal data class AudioFormatInfo(
    val codec: String? = null,
    val bitrate: Int? = null,
    val sampleRate: Int? = null,
    val bitDepth: Int? = null,
    val channels: Int? = null,
    val container: String? = null,
    val fileBytes: Long? = null,
    val filename: String? = null,
) {
    val bitrateText get() = bitrate?.takeIf { it > 0 }?.let { "${scaled(it)} кбит/с" }
    val sampleRateText get() = sampleRate?.takeIf { it > 0 }?.let {
        if (it < 1000) "$it Гц" else "${scaled(it)} кГц"
    }
    val depthText get() = bitDepth?.takeIf { it > 0 }?.let { "$it бит" }
    val channelsText get() = channels?.takeIf { it > 0 }?.let { "$it кан." }
    fun badge() = listOfNotNull(codec ?: container, bitrateText, sampleRateText, depthText, channelsText).joinToString(" · ")

    fun withFile(file: AudioFormatInfo) = copy(
        codec = codec ?: file.codec, bitrate = bitrate ?: file.bitrate,
        sampleRate = sampleRate ?: file.sampleRate, bitDepth = bitDepth ?: file.bitDepth,
        channels = channels ?: file.channels, container = container ?: file.container,
        fileBytes = file.fileBytes, filename = file.filename,
    )

    private fun scaled(value: Int) = BigDecimal.valueOf(value.toLong(), 3).stripTrailingZeros().toPlainString()

    companion object {
        fun codecName(mime: String?, codecs: String? = null): String? = when (mime?.lowercase()?.substringBefore(';')) {
            "audio/mpeg", "audio/mp3" -> "MP3"
            "audio/mp4a-latm", "audio/aac" -> "AAC"
            "audio/opus" -> "Opus"
            "audio/vorbis" -> "Vorbis"
            "audio/flac", "audio/x-flac" -> "FLAC"
            "audio/alac" -> "ALAC"
            "audio/raw" -> "PCM"
            "audio/ac3" -> "AC-3"
            "audio/eac3" -> "E-AC-3"
            else -> codecs?.takeIf(String::isNotBlank)
        }
    }
}
