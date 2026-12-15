package com.musiccli.android.lyrics

import android.content.Context
import android.net.Uri
import android.provider.MediaStore
import android.util.LruCache
import com.musiccli.android.sources.SourceHttp
import java.io.File
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.Request
import org.json.JSONObject

/** Sibling LRC and LRCLIB lookup adapted from Prime CD (MIT). */
internal class LyricsRepository(private val context: Context) {
    private data class Query(val uri: Uri, val title: String, val artist: String, val album: String?, val durationMs: Long)
    private val cache = LruCache<Query, Lyrics>(60)

    fun load(uri: Uri, title: String, artist: String, album: String?, durationMs: Long): Lyrics? {
        sidecar(uri)?.let { return it }
        if (artist.isBlank() || title.isBlank()) return null
        val query = Query(uri, title, artist, album, durationMs)
        cache.get(query)?.let { return it }
        val url = "https://lrclib.net/api/get".toHttpUrl().newBuilder()
            .addQueryParameter("track_name", title).addQueryParameter("artist_name", artist)
            .apply {
                album?.takeIf(String::isNotBlank)?.let { addQueryParameter("album_name", it) }
                if (durationMs > 0) addQueryParameter("duration", (durationMs / 1000).toString())
            }.build()
        val request = Request.Builder().url(url).header("User-Agent", "music-cli-android/0.5.0").build()
        val result = SourceHttp.client.newCall(request).execute().use { response ->
            if (response.code == 404) return null
            if (!response.isSuccessful) error("LRCLIB: HTTP ${response.code}")
            val body = response.body?.source() ?: return null
            if (body.request(MAX_BYTES + 1L)) return null
            val data = JSONObject(body.readUtf8())
            data.optString("syncedLyrics", "").takeIf { it.isNotBlank() && it != "null" }?.let(LrcParser::parse)
                ?.takeIf { it.synced }
                ?: LrcParser.plain(data.optString("plainLyrics", "").takeUnless { it == "null" }.orEmpty())
        }
        return result.takeIf { it.lines.isNotEmpty() }?.also { cache.put(query, it) }
    }

    fun readFile(uri: Uri): Lyrics? = context.contentResolver.openInputStream(uri)?.buffered()?.use { stream ->
        val bytes = ByteArray(MAX_BYTES + 1)
        var size = 0
        while (size < bytes.size) {
            val count = stream.read(bytes, size, bytes.size - size)
            if (count < 0) break
            size += count
        }
        if (size > MAX_BYTES) return null
        LrcParser.parse(bytes.decodeToString(endIndex = size)).takeIf { it.lines.isNotEmpty() }
    }

    @Suppress("DEPRECATION")
    private fun sidecar(uri: Uri): Lyrics? {
        val audio = runCatching {
            when (uri.scheme) {
                "file" -> uri.path
                "content" -> context.contentResolver.query(uri, arrayOf(MediaStore.MediaColumns.DATA), null, null, null)
                    ?.use { if (it.moveToFirst()) it.getString(0) else null }
                else -> null
            }
        }.getOrNull() ?: return null
        val file = File(audio)
        return runCatching {
            file.parentFile?.listFiles()?.firstOrNull {
                it.nameWithoutExtension == file.nameWithoutExtension && it.extension.equals("lrc", true)
            }?.takeIf { it.length() in 1L..MAX_BYTES.toLong() }
                ?.let { LrcParser.parse(it.readText()) }?.takeIf { it.lines.isNotEmpty() }
        }.getOrNull()
    }

    private companion object { const val MAX_BYTES = 512 * 1024 }
}
