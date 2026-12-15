package com.musiccli.android.sources

import com.musiccli.android.accounts.AccountProvider
import okhttp3.FormBody
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject

/** Catalog methods and owner/audio identifiers adapted from Prime CD (MIT). */
internal class VkMusicClient(
    private val token: () -> String?,
    private val http: OkHttpClient = SourceHttp.client,
) : StreamingSource {
    override val provider = AccountProvider.Vk
    override val scheme = "vk"

    private fun call(method: String, params: Map<String, String> = emptyMap(), credential: String? = token()): JSONObject {
        if (credential.isNullOrBlank()) throw SourceException("Подключи токен с доступом к VK Музыке.")
        val form = FormBody.Builder().add("access_token", credential).add("v", "5.131").add("lang", "ru")
        params.forEach { (key, value) -> form.add(key, value) }
        val request = Request.Builder().url(BASE.newBuilder().addPathSegment(method).build()).post(form.build()).build()
        return SourceHttp.json(request, provider.label, http).apply {
            optJSONObject("error")?.let {
                throw SourceException(when (it.optInt("error_code")) {
                    5, 27, 28 -> "VK не принял токен. Подключи аккаунт снова."
                    7, 15, 201, 203 -> "VK не разрешил доступ к аудио для этого токена или трека."
                    else -> "VK Музыка отклонила запрос (код ${it.optInt("error_code")})."
                })
            }
        }
    }

    override fun validate(token: String) {
        call("audio.get", mapOf("count" to "1"), token)
    }

    private fun tracks(method: String, params: Map<String, String> = emptyMap()) = parseTracks(call(method, params))
    override fun search(query: String) = tracks("audio.search", mapOf("q" to query, "count" to "100"))
    override fun collection() = tracks("audio.get", mapOf("count" to "100"))
    override fun recommendations() = tracks("audio.getRecommendations", mapOf("count" to "100", "shuffle" to "1"))

    override fun playlists(): List<SourcePlaylist> =
        call("audio.getPlaylists", mapOf("count" to "100")).optJSONObject("response")?.optJSONArray("items").objects()
            .mapNotNull { item ->
                val id = itemId(item) ?: return@mapNotNull null
                SourcePlaylist(id, item.value("title") ?: return@mapNotNull null)
            }

    override fun playlist(id: String): List<SourceTrack> {
        require(ID.matches(id))
        val parts = id.split('_')
        val params = mutableMapOf("owner_id" to parts[0], "playlist_id" to parts[1], "album_id" to parts[1], "count" to "100")
        parts.getOrNull(2)?.let { params["access_key"] = it }
        return tracks("audio.get", params)
    }

    override fun resolve(id: String): ResolvedStream {
        require(ID.matches(id))
        val track = call("audio.getById", mapOf("audios" to id)).optJSONArray("response").objects().firstOrNull()
        return parseStream(track) ?: throw SourceException("Этот трек недоступен для воспроизведения в VK Музыке.")
    }

    companion object {
        private val BASE = "https://api.vk.com/method/".toHttpUrl()
        private val ID = Regex("-?[0-9]+_[0-9]+(?:_[A-Za-z0-9]+)?")

        private fun itemId(item: JSONObject): String? {
            val owner = item.optLong("owner_id").takeIf { it != 0L } ?: return null
            val id = item.optLong("id").takeIf { it > 0L } ?: return null
            val key = item.value("access_key")?.takeIf { it.matches(Regex("[A-Za-z0-9]+")) }
            return listOfNotNull(owner.toString(), id.toString(), key).joinToString("_")
        }

        fun parseTracks(root: JSONObject): List<SourceTrack> =
            root.optJSONObject("response")?.optJSONArray("items").objects().mapNotNull(::parseTrack)

        fun parseTrack(item: JSONObject): SourceTrack? {
            val id = itemId(item) ?: return null
            val title = item.value("title") ?: return null
            val album = item.optJSONObject("album")
            val image = album?.optJSONObject("thumb")
            val stream = parseStream(item)
            val available = stream != null || (!restricted(item) && item.value("url") == null)
            return SourceTrack(id, title + item.value("subtitle")?.let { " ($it)" }.orEmpty(),
                item.value("artist").orEmpty(), album?.value("title"),
                httpsUrl(image?.value("photo_600") ?: image?.value("photo_300")),
                item.optLong("duration").takeIf { it in 1..Long.MAX_VALUE / 1000 }?.times(1000),
                available, stream?.mime == HLS_MIME)
        }

        private fun restricted(item: JSONObject) =
            item.optInt("content_restricted") != 0 || item.optBoolean("content_restricted")

        fun parseStream(item: JSONObject?): ResolvedStream? {
            if (item == null || restricted(item)) return null
            val url = httpsUrl(item.value("url"))?.takeUnless { "audio_api_unavailable" in it } ?: return null
            return ResolvedStream(url, if (".m3u8" in url.substringBefore('?').lowercase()) HLS_MIME else "audio/mpeg")
        }
    }
}
