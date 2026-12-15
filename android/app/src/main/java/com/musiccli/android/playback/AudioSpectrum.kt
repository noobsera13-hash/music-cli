@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.musiccli.android.playback

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import androidx.media3.common.audio.BaseAudioProcessor
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.ln1p
import kotlin.math.sqrt
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

internal object AudioSpectrum {
    @Volatile var visible = false
    private val levels = MutableStateFlow(FloatArray(24))
    val bands = levels.asStateFlow()

    fun publish(bands: FloatArray) { levels.value = bands }
    fun reset() { levels.value = FloatArray(24) }
}

/** Measures decoded PCM in the playback pipeline and forwards exactly the original bytes. */
internal class SpectrumAudioProcessor : BaseAudioProcessor() {
    private val window = DoubleArray(512)
    private var count = 0
    private var skip = 0
    private var coefficients = DoubleArray(24)
    private val hann = DoubleArray(window.size) { 0.5 - 0.5 * cos(2 * PI * it / (window.size - 1)) }

    override fun onConfigure(inputAudioFormat: AudioProcessor.AudioFormat): AudioProcessor.AudioFormat =
        if (inputAudioFormat.encoding == C.ENCODING_PCM_16BIT) inputAudioFormat else AudioProcessor.AudioFormat.NOT_SET

    override fun onFlush() {
        count = 0
        skip = 0
        val rate = inputAudioFormat.sampleRate.takeIf { it > 0 } ?: return
        coefficients = DoubleArray(24) { band ->
            val frequency = 90 * Math.pow(6300.0 / 90, band / 23.0)
            2 * cos(2 * PI * frequency.coerceAtMost(rate * 0.48) / rate)
        }
    }

    override fun queueInput(inputBuffer: ByteBuffer) {
        if (!inputBuffer.hasRemaining()) return
        if (AudioSpectrum.visible) {
            val sample = inputBuffer.duplicate().order(ByteOrder.LITTLE_ENDIAN)
            val channels = inputAudioFormat.channelCount
            val frameBytes = channels * 2
            while (frameBytes > 0 && sample.remaining() >= frameBytes) {
                if (skip > 0) {
                    val frames = minOf(skip, sample.remaining() / frameBytes)
                    skip -= frames
                    sample.position(sample.position() + frames * frameBytes)
                    continue
                }
                var magnitude = 0
                repeat(channels) { magnitude += sample.short.toInt() }
                window[count] = magnitude.toDouble() / channels / 32768 * hann[count]
                if (++count == window.size) {
                    AudioSpectrum.publish(FloatArray(coefficients.size) { band ->
                        val coefficient = coefficients[band]
                        var prev = 0.0
                        var prev2 = 0.0
                        for (value in window) {
                            val current = value + coefficient * prev - prev2
                            prev2 = prev
                            prev = current
                        }
                        val power = prev * prev + prev2 * prev2 - coefficient * prev * prev2
                        (ln1p(sqrt(power.coerceAtLeast(0.0)) / 3) / 3).toFloat().coerceIn(0f, 1f)
                    })
                    count = 0
                    skip = (inputAudioFormat.sampleRate / 20 - window.size).coerceAtLeast(0)
                }
            }
        } else {
            count = 0
            skip = 0
        }
        replaceOutputBuffer(inputBuffer.remaining()).put(inputBuffer).flip()
    }
}
