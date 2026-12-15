package com.musiccli.android.library

import android.content.ContentValues
import android.content.Context
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.media.MediaMuxer
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import com.musiccli.android.playback.PlayingTrack
import com.musiccli.android.playback.StreamResolver
import com.musiccli.android.sources.HLS_MIME
import com.musiccli.android.sources.SourceException
import com.musiccli.android.sources.SourceHttp
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.ensureActive
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Request
import kotlin.coroutines.CoroutineContext

internal class OfflineSaver(private val context: Context, private val streams: StreamResolver) {
    private val http = SourceHttp.client.newBuilder().callTimeout(0, TimeUnit.SECONDS)
        .readTimeout(20, TimeUnit.SECONDS).followRedirects(true).followSslRedirects(false).build()

    fun save(track: PlayingTrack, legacyFolder: Uri?, job: CoroutineContext): String {
        val audio = streams.resolve(track.uri)
        val url = audio.url.toHttpUrlOrNull()?.takeIf { it.isHttps } ?: throw SourceException("Ссылка на аудио недоступна.")
        val type = when (audio.mime) {
            HLS_MIME, "audio/mp4" -> "audio/mp4" to "m4a"
            "audio/webm" -> "audio/webm" to "webm"
            "audio/mpeg" -> "audio/mpeg" to "mp3"
            else -> throw SourceException("Формат потока не поддерживает сохранение.")
        }
        val display = listOf(track.artist, track.title).filter(String::isNotBlank).joinToString(" - ")
            .replace(Regex("""[\x00-\x1f\\/:*?"<>|]"""), "_").trim(' ', '.').take(120).ifBlank { "track" }
        val filename = "$display.${type.second}"
        val resolver = context.contentResolver
        val destination = if (Build.VERSION.SDK_INT >= 29) {
            val values = ContentValues().apply {
                put(MediaStore.Audio.Media.DISPLAY_NAME, filename)
                put(MediaStore.Audio.Media.TITLE, track.title)
                put(MediaStore.Audio.Media.ARTIST, track.artist)
                track.album?.let { put(MediaStore.Audio.Media.ALBUM, it) }
                put(MediaStore.Audio.Media.MIME_TYPE, type.first)
                put(MediaStore.Audio.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MUSIC}/music-cli")
                put(MediaStore.Audio.Media.IS_PENDING, 1)
            }
            resolver.insert(MediaStore.Audio.Media.EXTERNAL_CONTENT_URI, values)
        } else {
            val folder = legacyFolder ?: throw SourceException("Выбери папку Music.")
            val parent = DocumentsContract.buildDocumentUriUsingTree(folder, DocumentsContract.getTreeDocumentId(folder))
            DocumentsContract.createDocument(resolver, parent, type.first, filename)
        } ?: throw SourceException("Не удалось создать музыкальный файл.")

        try {
            resolver.openOutputStream(destination, "w")?.buffered()?.use { output ->
                if (audio.mime == HLS_MIME) {
                    copyHls(url, output, job)
                } else {
                    if (type.second == "mp3") output.write(id3(track))
                    transfer(url, output, job, MAX_BYTES)
                }
            } ?: throw SourceException("Не удалось открыть файл для записи.")
            job.ensureActive()
            if (Build.VERSION.SDK_INT >= 29) {
                val changes = ContentValues().apply { put(MediaStore.Audio.Media.IS_PENDING, 0) }
                check(resolver.update(destination, changes, null, null) == 1) { "Не удалось опубликовать аудиофайл." }
            }
        } catch (e: Exception) {
            runCatching {
                if (Build.VERSION.SDK_INT >= 29) resolver.delete(destination, null, null)
                else DocumentsContract.deleteDocument(resolver, destination)
            }
            throw e
        }
        return filename
    }

    private fun copyHls(url: HttpUrl, output: OutputStream, job: CoroutineContext) {
        val media = hlsPlaylist(url, job)
        val downloaded = File.createTempFile("offline-", ".stream", context.cacheDir)
        val remuxed = File.createTempFile("offline-", ".m4a", context.cacheDir)
        try {
            var remaining = MAX_BYTES
            downloaded.outputStream().buffered().use { staging ->
                media.forEach { remaining -= transfer(it, staging, job, remaining) }
            }
            remux(downloaded, remuxed, job)
            remuxed.inputStream().use { it.copyTo(output) }
        } finally {
            downloaded.delete()
            remuxed.delete()
        }
    }

    private fun hlsPlaylist(address: HttpUrl, job: CoroutineContext): List<HttpUrl> {
        fun manifest(url: HttpUrl): Pair<HttpUrl, List<String>> {
            job.ensureActive()
            return http.newCall(Request.Builder().url(url).build()).execute().use { response ->
                val body = response.body?.source()
                if (!response.isSuccessful || body == null || body.request(2_000_001L)) {
                    throw SourceException("Не удалось открыть HLS-плейлист.")
                }
                response.request.url to body.readUtf8().lineSequence().map(String::trim).filter(String::isNotEmpty).toList()
            }
        }
        fun segment(base: HttpUrl, value: String): HttpUrl =
            base.resolve(value)?.takeIf { it.isHttps && it.username.isEmpty() && it.password.isEmpty() }
                ?: throw SourceException("HLS содержит недоступный адрес сегмента.")
        var (base, lines) = manifest(address)
        val best = lines.mapIndexedNotNull { index, line ->
            if (!line.startsWith("#EXT-X-STREAM-INF:")) return@mapIndexedNotNull null
            val bandwidth = Regex("""(?:[:,])BANDWIDTH=(\d+)""").find(line)?.groupValues?.get(1)?.toLongOrNull() ?: 0L
            val path = lines.getOrNull(index + 1)?.takeUnless { it.startsWith('#') } ?: return@mapIndexedNotNull null
            bandwidth to path
        }.maxByOrNull { it.first }
        if (best != null) {
            val variant = manifest(segment(base, best.second))
            base = variant.first
            lines = variant.second
        }
        if (lines.firstOrNull() != "#EXTM3U" || "#EXT-X-ENDLIST" !in lines ||
            lines.any { it.startsWith("#EXT-X-BYTERANGE") || it.startsWith("#EXT-X-DISCONTINUITY") ||
                (it.startsWith("#EXT-X-KEY:") && !it.startsWith("#EXT-X-KEY:METHOD=NONE")) }) {
            throw SourceException("Этот HLS-поток можно слушать только онлайн.")
        }
        val parts = lines.mapNotNull { line ->
            when {
                line.startsWith("#EXT-X-MAP:") -> Regex("""URI="([^"]+)"""").find(line)?.groupValues?.get(1)
                !line.startsWith('#') -> line
                else -> null
            }
        }
        if (parts.isEmpty() || parts.size > 2000) throw SourceException("HLS-плейлист пуст или слишком большой.")
        return parts.map { segment(base, it) }
    }

    private fun remux(source: File, target: File, job: CoroutineContext) {
        val extractor = MediaExtractor()
        var muxer: MediaMuxer? = null
        try {
            extractor.setDataSource(source.absolutePath)
            val index = (0 until extractor.trackCount).firstOrNull {
                extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME) == "audio/mp4a-latm"
            } ?: throw SourceException("HLS не содержит дорожку AAC для сохранения.")
            val format = extractor.getTrackFormat(index)
            extractor.selectTrack(index)
            val writer = MediaMuxer(target.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
            muxer = writer
            val track = writer.addTrack(format)
            writer.start()
            val buffer = ByteBuffer.allocate(1024 * 1024)
            val info = MediaCodec.BufferInfo()
            val start = extractor.sampleTime.coerceAtLeast(0)
            while (true) {
                job.ensureActive()
                buffer.clear()
                val count = extractor.readSampleData(buffer, 0)
                if (count < 0) break
                val flags = if (extractor.sampleFlags and MediaExtractor.SAMPLE_FLAG_SYNC != 0) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                info.set(0, count, (extractor.sampleTime - start).coerceAtLeast(0), flags)
                writer.writeSampleData(track, buffer, info)
                if (!extractor.advance()) break
            }
            writer.stop()
        } finally {
            runCatching { muxer?.release() }
            extractor.release()
        }
    }

    private fun transfer(url: HttpUrl, output: OutputStream, job: CoroutineContext, limit: Long): Long =
        http.newCall(Request.Builder().url(url).build()).execute().use { response ->
            val body = response.body
            if (!response.isSuccessful || body == null) throw SourceException("Не удалось скачать аудио (HTTP ${response.code}).")
            if (body.contentLength() > limit) throw SourceException("Аудиофайл слишком большой.")
            body.byteStream().use { copy(it, output, job, limit) }
        }

    private fun copy(input: InputStream, output: OutputStream, job: CoroutineContext, limit: Long): Long {
        val buffer = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
            job.ensureActive()
            val count = input.read(buffer)
            if (count < 0) break
            total += count
            if (total > limit) throw SourceException("Аудиофайл слишком большой.")
            output.write(buffer, 0, count)
        }
        if (total == 0L) throw SourceException("Сервер прислал пустой аудиофайл.")
        return total
    }

    private fun id3(track: PlayingTrack): ByteArray {
        fun synchsafe(size: Int) = ByteArray(4) { (size ushr ((3 - it) * 7) and 127).toByte() }
        val frames = mapOf("TIT2" to track.title, "TPE1" to track.artist, "TALB" to track.album.orEmpty())
            .filterValues(String::isNotBlank).map { (key, value) ->
                val text = byteArrayOf(3) + value.toByteArray()
                key.toByteArray(Charsets.US_ASCII) + synchsafe(text.size) + byteArrayOf(0, 0) + text
            }.fold(byteArrayOf(), ByteArray::plus)
        return byteArrayOf(73, 68, 51, 4, 0, 0) + synchsafe(frames.size) + frames
    }

    private companion object { const val MAX_BYTES = 250L * 1024 * 1024 }
}
