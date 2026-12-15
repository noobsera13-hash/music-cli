package com.musiccli.android.library

import android.content.Context
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.provider.MediaStore
import com.musiccli.android.playback.AudioFormatInfo

internal object LocalAudioDetails {
    fun read(context: Context, uri: Uri): AudioFormatInfo {
        val projection = arrayOf(MediaStore.MediaColumns.DISPLAY_NAME, MediaStore.MediaColumns.SIZE, MediaStore.MediaColumns.MIME_TYPE)
        val file = runCatching {
            context.contentResolver.query(uri, projection, null, null, null)?.use { cursor ->
                if (!cursor.moveToFirst()) return@use null
                AudioFormatInfo(filename = cursor.getString(0), fileBytes = cursor.getLong(1).takeIf { it > 0 },
                    container = cursor.getString(2))
            }
        }.getOrNull() ?: AudioFormatInfo()
        val retriever = MediaMetadataRetriever()
        val bitrate = try {
            retriever.setDataSource(context, uri)
            retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_BITRATE)?.toIntOrNull()?.takeIf { it > 0 }
        } catch (_: Exception) {
            null
        } finally {
            runCatching { retriever.release() }
        }
        val extractor = MediaExtractor()
        return try {
            extractor.setDataSource(context, uri, emptyMap())
            val format = (0 until extractor.trackCount).asSequence().map(extractor::getTrackFormat)
                .firstOrNull { it.getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true }
            val depth = format?.positive("bits-per-sample")
                ?: readContainerDepth(context, uri, file.filename)
                ?: format?.positive(MediaFormat.KEY_PCM_ENCODING)?.let { pcm ->
                    when (pcm) {
                        2 -> 16
                        3 -> 8
                        4, 22 -> 32
                        21 -> 24
                        else -> null
                    }
                }
            format?.let {
                AudioFormatInfo(
                    AudioFormatInfo.codecName(it.getString(MediaFormat.KEY_MIME)),
                    it.positive(MediaFormat.KEY_BIT_RATE) ?: bitrate,
                    it.positive(MediaFormat.KEY_SAMPLE_RATE), depth, it.positive(MediaFormat.KEY_CHANNEL_COUNT),
                ).withFile(file)
            } ?: file.copy(bitrate = bitrate)
        } catch (_: Exception) {
            file.copy(bitrate = bitrate)
        } finally {
            extractor.release()
        }
    }

    private fun readContainerDepth(context: Context, uri: Uri, filename: String?): Int? {
        val extension = filename?.substringAfterLast('.')?.lowercase()
        if (extension !in setOf("flac", "wav")) return null
        return runCatching {
            context.contentResolver.openInputStream(uri)?.use { stream ->
                val data = ByteArray(65_536)
                var total = 0
                while (total < data.size) {
                    val count = stream.read(data, total, data.size - total)
                    if (count < 0) break
                    total += count
                }
                when (extension) {
                    "flac" -> if (total >= 42 && String(data, 0, 4, Charsets.US_ASCII) == "fLaC" &&
                        data[4].toInt() and 127 == 0) {
                        (((data[20].toInt() and 1) shl 4) or ((data[21].toInt() and 0xf0) shr 4)) + 1
                    } else null
                    else -> wavDepth(data, total)
                }
            }
        }.getOrNull()
    }

    private fun wavDepth(data: ByteArray, total: Int): Int? {
        if (total < 36 || String(data, 0, 4, Charsets.US_ASCII) != "RIFF" ||
            String(data, 8, 4, Charsets.US_ASCII) != "WAVE") return null
        val bytes = java.nio.ByteBuffer.wrap(data).order(java.nio.ByteOrder.LITTLE_ENDIAN)
        fun word(index: Int) = bytes.getShort(index).toInt() and 0xffff
        var position = 12
        while (position <= total - 8) {
            val size = bytes.getInt(position + 4)
            if (size < 0 || size > total - position - 8) break
            if (size >= 16 && String(data, position, 4, Charsets.US_ASCII) == "fmt ") {
                val format = word(position + 8)
                return when (format) {
                    1, 3 -> word(position + 22).takeIf { it in 1..64 }
                    0xfffe -> if (size >= 40) word(position + 26).takeIf { it in 1..64 } else null
                    else -> null
                }
            }
            position += 8 + size + size % 2
        }
        return null
    }

    private fun MediaFormat.positive(key: String) = if (containsKey(key)) getInteger(key).takeIf { it > 0 } else null
}
