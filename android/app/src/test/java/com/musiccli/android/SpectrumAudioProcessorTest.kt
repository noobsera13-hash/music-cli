@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.musiccli.android

import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor
import com.musiccli.android.playback.AudioSpectrum
import com.musiccli.android.playback.SpectrumAudioProcessor
import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.*
import org.junit.Test

class SpectrumAudioProcessorTest {
    @Test fun acceptsMedia3SharedEmptyBuffer() {
        val processor = SpectrumAudioProcessor()
        processor.queueInput(AudioProcessor.EMPTY_BUFFER)
        assertFalse(processor.output.hasRemaining())
    }

    @Test fun visualizationDoesNotModifyOrDropTheAudio() {
        val processor = SpectrumAudioProcessor()
        processor.configure(AudioProcessor.AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT))
        processor.flush()
        val input = ByteArray(4096) { it.toByte() }
        val buffer = ByteBuffer.allocateDirect(input.size).order(ByteOrder.nativeOrder())
        buffer.put(input).flip()
        AudioSpectrum.visible = true
        try {
            processor.queueInput(buffer)
            val result = ByteArray(input.size)
            processor.output.get(result)
            assertFalse(buffer.hasRemaining())
            assertArrayEquals(input, result)
        } finally {
            AudioSpectrum.visible = false
            AudioSpectrum.reset()
        }
    }
}
