package com.musiccli.android.sources

import android.net.Uri
import com.musiccli.android.accounts.AccountProvider
import com.musiccli.android.playback.QueueTrack
import java.io.IOException
import java.util.concurrent.TimeUnit
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject

internal class SourceException(message: String) : IOException(message)

internal data class SourceTrack(
    val id: String,
    val title: String,
    val artist: String,
    val album: String? = null,
    val artwork: String? = null,
    val durationMs: Long? = null,
    val available: Boolean = true,
    val hls: Boolean = false,
) {
    fun toQueueTrack(source: StreamingSource) = QueueTrack(
        Uri.Builder().scheme(source.scheme).authority("track").appendPath(id).build(),
        title, artist, album, artwork?.let(Uri::parse), durationMs, source.provider.label, null,
        mimeType = if (hls) HLS_MIME else null,
    )
}

internal data class SourcePlaylist(val id: String, val title: String)
internal data class ResolvedStream(val url: String, val mime: String? = null)
internal const val HLS_MIME = "application/x-mpegURL"

internal interface StreamingSource {
    val provider: AccountProvider
    val scheme: String
    fun validate(token: String)
    fun search(query: String): List<SourceTrack>
    fun collection(): List<SourceTrack>
    fun playlists(): List<SourcePlaylist>
    fun playlist(id: String): List<SourceTrack>
    fun recommendations(): List<SourceTrack>
    fun resolve(id: String): ResolvedStream
}

internal object SourceHttp {
    val client = OkHttpClient.Builder().callTimeout(15, TimeUnit.SECONDS).followRedirects(false).build()

    fun text(request: Request, service: String, http: OkHttpClient = client, limit: Long = 8L * 1024 * 1024): String =
        http.newCall(request).execute().use { response ->
            when (response.code) {
                401, 403 -> throw SourceException("$service ограничил доступ. Проверь аккаунт и разрешения.")
                404, 451 -> throw SourceException("$service: трек или плейлист недоступен.")
            }
            if (!response.isSuccessful) throw SourceException("$service: ошибка HTTP ${response.code}.")
            val body = response.body?.source() ?: throw SourceException("$service прислал пустой ответ.")
            if (body.request(limit + 1)) throw SourceException("$service прислал слишком большой ответ.")
            body.readUtf8()
        }

    fun json(request: Request, service: String, http: OkHttpClient = client) =
        JSONObject(text(request, service, http))
}

internal fun JSONArray?.objects(): List<JSONObject> =
    if (this == null) emptyList() else (0 until length()).mapNotNull(::optJSONObject)

internal fun JSONObject.value(key: String): String? =
    opt(key)?.takeUnless { it == JSONObject.NULL }?.toString()?.takeIf(String::isNotBlank)

internal fun httpsUrl(value: String?): String? = value?.toHttpUrlOrNull()
    ?.takeIf { it.isHttps && it.username.isEmpty() && it.password.isEmpty() }
    ?.toString()
