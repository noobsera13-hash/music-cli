package com.musiccli.android.sources

import com.musiccli.android.accounts.AccountProvider
import java.security.MessageDigest
import okhttp3.FormBody
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject

/** Music API catalog and MP3 resolution adapted from Prime CD (MIT). */
internal class YandexMusicClient(
    private val token: () -> String?,
    private val http: OkHttpClient = SourceHttp.client,
) : StreamingSource {
    override val provider = AccountProvider.Yandex
    override val scheme = "ym"
    private val service get() = provider.label

    override fun validate(token: String) { accountId(token) }

    private fun call(
        path: String, query: Map<String, String> = emptyMap(),
        form: FormBody? = null, credential: String? = token(),
    ): JSONObject {
        val url = BASE.newBuilder().addPathSegments(path).apply {
            query.forEach { (key, value) -> addQueryParameter(key, value) }
        }.build()
        val request = Request.Builder().url(url)
            .header("X-Yandex-Music-Client", "YandexMusicAndroid/24023621")
        credential?.let { request.header("Authorization", "OAuth $it") }
        form?.let(request::post)
        return SourceHttp.json(request.build(), service, http).also {
            if (it.has("error")) throw SourceException("Яндекс Музыка отклонила запрос.")
        }
    }

    private fun accountId(credential: String? = token()): String {
        if (credential.isNullOrBlank()) throw SourceException("Подключи аккаунт Яндекс Музыки.")
        return call("account/status", credential = credential).optJSONObject("result")
            ?.optJSONObject("account")?.value("uid")?.takeIf { it.toLongOrNull()?.let { uid -> uid > 0 } == true }
            ?: throw SourceException("Яндекс Музыка не приняла токен.")
    }

    override fun search(query: String) = parseTracks(call("search", mapOf("text" to query, "type" to "track"))
        .optJSONObject("result")?.optJSONObject("tracks")?.optJSONArray("results"))

    override fun collection(): List<SourceTrack> {
        val ids = call("users/${accountId()}/likes/tracks").optJSONObject("result")
            ?.optJSONObject("library")?.optJSONArray("tracks").objects().mapNotNull { it.value("id") }
        return findTracks(ids)
    }

    override fun playlists(): List<SourcePlaylist> {
        val uid = accountId()
        val own = call("users/$uid/playlists/list").optJSONArray("result").objects()
        val saved = runCatching { call("users/$uid/likes/playlists").optJSONArray("result").objects() }
            .getOrDefault(emptyList()).mapNotNull { it.optJSONObject("playlist") }
        return (own + saved).mapNotNull { item ->
            val owner = item.optJSONObject("owner")?.value("uid") ?: item.value("uid") ?: uid
            val kind = item.value("kind") ?: return@mapNotNull null
            val title = item.value("title") ?: return@mapNotNull null
            SourcePlaylist("$owner:$kind", title)
        }.distinctBy { it.id }
    }

    override fun playlist(id: String): List<SourceTrack> {
        val (owner, kind) = id.split(':', limit = 2).takeIf { it.size == 2 }
            ?: throw SourceException("Некорректная ссылка на плейлист Яндекса.")
        require(owner.matches(Regex("[A-Za-z0-9._-]+")) && kind.isNotEmpty() && kind.all(Char::isDigit))
        return playlistTracks(call("users/$owner/playlists/$kind", mapOf("rich-tracks" to "true")).optJSONObject("result"))
    }

    fun album(id: String): List<SourceTrack> =
        call("albums/$id/with-tracks").optJSONObject("result")?.optJSONArray("volumes")?.let { discs ->
            (0 until discs.length()).flatMap { parseTracks(discs.optJSONArray(it)) }
        }.orEmpty()

    fun track(id: String) = findTracks(listOf(id))

    fun playlistByUuid(id: String): List<SourceTrack> =
        playlistTracks(call("playlist/$id", mapOf("rich-tracks" to "true")).optJSONObject("result"))

    private fun playlistTracks(data: JSONObject?): List<SourceTrack> {
        val entries = data?.optJSONArray("tracks").objects()
        val lookup = findTracks(entries.filter { it.optJSONObject("track") == null }.mapNotNull { it.value("id") })
            .associateBy { it.id }
        return entries.mapNotNull { parseTrack(it.optJSONObject("track")) ?: lookup[it.value("id")] }
    }

    private fun findTracks(ids: List<String>) = ids.take(500).chunked(100).flatMap {
        val form = FormBody.Builder().add("track-ids", it.joinToString(",")).build()
        parseTracks(call("tracks", form = form).optJSONArray("result"))
    }

    override fun recommendations(): List<SourceTrack> {
        if (token() == null) throw SourceException("Подключи аккаунт для «Моей волны».")
        return call("rotor/station/user:onyourwave/tracks", mapOf("settings2" to "true"))
            .optJSONObject("result")?.optJSONArray("sequence").objects().mapNotNull { parseTrack(it.optJSONObject("track")) }
    }

    override fun resolve(id: String): ResolvedStream {
        require(id.matches(Regex("[0-9]+(?::[0-9]+)?")))
        val info = call("tracks/$id/download-info").optJSONArray("result").objects()
            .filter { it.optString("codec") == "mp3" && !it.optBoolean("preview") }
            .maxByOrNull { it.optInt("bitrateInKbps") }
        val link = httpsUrl(info?.value("downloadInfoUrl")) ?: throw SourceException("Яндекс не предоставил полный аудиопоток.")
        val xml = SourceHttp.text(Request.Builder().url(link).build(), service, http, limit = 65_536)
        val url = parseDownloadInfo(xml) ?: throw SourceException("Не удалось прочитать ссылку на аудио Яндекса.")
        return ResolvedStream(url, "audio/mpeg")
    }

    companion object {
        private val BASE = "https://api.music.yandex.net".toHttpUrl()

        fun parseTracks(tracks: JSONArray?) = tracks.objects().mapNotNull(::parseTrack)

        fun parseTrack(track: JSONObject?): SourceTrack? {
            val id = track?.value("id")?.takeIf { it.matches(Regex("[0-9]+(?::[0-9]+)?")) } ?: return null
            val title = track.value("title") ?: return null
            if (track.value("type") in setOf("podcast", "audiobook", "audiobook-episode")) return null
            val album = track.optJSONArray("albums").objects().firstOrNull()
            val cover = (track.value("coverUri") ?: album?.value("coverUri"))?.replace("%%", "400x400")
            val artwork = cover?.let { httpsUrl(if ("://" in it) it else "https://$it") }
            return SourceTrack(id, title + track.value("version")?.let { " ($it)" }.orEmpty(),
                track.optJSONArray("artists").objects().mapNotNull { it.value("name") }.joinToString(", "),
                album?.value("title"), artwork, track.optLong("durationMs").takeIf { it > 0 },
                !track.has("available") || track.optBoolean("available") || track.optBoolean("availableForPremiumUsers"))
        }

        fun parseDownloadInfo(xml: String): String? {
            fun tag(name: String) = Regex("<$name>([^<]+)</$name>").find(xml)?.groupValues?.get(1)
            val host = tag("host")?.takeIf { it.matches(Regex("[a-zA-Z0-9.-]+")) } ?: return null
            val path = tag("path")?.takeIf { it.startsWith("/") && !it.startsWith("//") } ?: return null
            val secret = tag("s") ?: return null
            val ts = tag("ts")?.takeIf { it.all(Char::isDigit) } ?: return null
            val signature = MessageDigest.getInstance("MD5").digest(("XGRlBW9FXlekgbPrRHuSiA" + path.drop(1) + secret).toByteArray())
                .joinToString("") { "%02x".format(it) }
            return httpsUrl("https://$host/get-mp3/$signature/$ts$path")
        }
    }
}
