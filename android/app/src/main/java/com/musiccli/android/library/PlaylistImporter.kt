package com.musiccli.android.library

import com.musiccli.android.sources.SourceException
import com.musiccli.android.sources.SourceHttp
import com.musiccli.android.sources.YandexMusicClient
import com.musiccli.android.sources.objects
import com.musiccli.android.sources.value
import com.musiccli.android.ytm.YtmClient
import com.musiccli.android.ytm.YtmParser
import com.musiccli.android.ytm.YtmTrack
import kotlin.math.abs
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject

/** Public catalog adapters and CSV import inspired by Prime CD (MIT). */
internal class PlaylistImporter(private val ytm: YtmClient, private val yandex: YandexMusicClient) {
    enum class Provider { YouTube, Spotify, Yandex, Deezer, AppleMusic }
    data class Link(val provider: Provider, val kind: String, val id: String, val url: HttpUrl)
    data class Wanted(val title: String, val artist: String = "", val durationMs: Long? = null)
    data class Tracklist(val requested: List<Wanted> = emptyList(), val youtube: List<YtmTrack> = emptyList())

    suspend fun read(input: String): Tracklist {
        val text = input.trim().removePrefix("\uFEFF")
        if (text.isBlank()) throw SourceException("Вставь ссылку или список треков.")
        if (text.lines().count(String::isNotBlank) != 1 || !text.startsWith("http", true)) {
            return Tracklist(requested = parseText(text).take(LIMIT))
        }
        val link = parseLink(text) ?: throw SourceException("Ссылка не распознана. Подойдут публичные плейлисты или CSV.")
        return when (link.provider) {
            Provider.YouTube -> Tracklist(youtube = if (link.kind == "playlist") ytm.playlist(link.id) else listOf(youtubeTrack(link)))
            Provider.Spotify -> Tracklist(requested = spotify(link))
            Provider.AppleMusic -> Tracklist(requested = apple(link))
            Provider.Deezer -> Tracklist(requested = deezer(link))
            Provider.Yandex -> {
                val tracks = when (link.kind) {
                    "user" -> yandex.playlist(link.id)
                    "playlist" -> yandex.playlistByUuid(link.id)
                    "album" -> yandex.album(link.id)
                    else -> yandex.track(link.id)
                }
                Tracklist(requested = tracks.take(LIMIT).map { Wanted(it.title, it.artist, it.durationMs) })
            }
        }
    }

    private fun youtubeTrack(link: Link): YtmTrack {
        val url = "https://www.youtube.com/oembed".toHttpUrl().newBuilder()
            .addQueryParameter("url", "https://www.youtube.com/watch?v=${link.id}")
            .addQueryParameter("format", "json").build()
        val info = runCatching { JSONObject(get(url, "YouTube")) }.getOrNull()
        return YtmTrack(link.id, info?.value("title") ?: link.id, info?.value("author_name").orEmpty(), null, null,
            info?.value("thumbnail_url"))
    }

    private fun spotify(link: Link): List<Wanted> {
        val url = "https://open.spotify.com/embed/${link.kind}/${link.id}".toHttpUrl()
        val entity = embedded(get(url, "Spotify"), "__NEXT_DATA__")?.let(::JSONObject)
            ?.optJSONObject("props")?.optJSONObject("pageProps")?.optJSONObject("state")
            ?.optJSONObject("data")?.optJSONObject("entity")
            ?: throw SourceException("Spotify не показал список. Проверь публичность плейлиста.")
        val tracks = entity.optJSONArray("trackList")?.objects()
        return if (tracks == null) {
            val title = entity.value("name") ?: entity.value("title") ?: return emptyList()
            listOf(Wanted(title, entity.optJSONArray("artists").objects().mapNotNull { it.value("name") }.joinToString(", "),
                entity.optLong("duration").takeIf { it > 0 }))
        } else tracks.take(LIMIT).mapNotNull { track ->
            val title = track.value("title") ?: return@mapNotNull null
            Wanted(title, track.value("subtitle").orEmpty().substringBefore(',').trim(), track.optLong("duration").takeIf { it > 0 })
        }
    }

    private fun apple(link: Link): List<Wanted> {
        val html = get(link.url, "Apple Music")
        val json = embedded(html, "serialized-server-data")
            ?: throw SourceException("Apple Music не показал список. Проверь публичность плейлиста.")
        val results = mutableListOf<Wanted>()
        var headerArtist = ""
        fun scan(node: Any?) {
            if (results.size >= LIMIT) return
            when (node) {
                is JSONArray -> (0 until node.length()).forEach { scan(node.opt(it)) }
                is JSONObject -> {
                    val kind = node.optString("itemKind")
                    val items = node.optJSONArray("items").objects()
                    if (kind.contains("DetailHeader", true)) {
                        headerArtist = items.firstOrNull()?.optJSONArray("subtitleLinks")?.optJSONObject(0)?.value("title").orEmpty()
                    }
                    if (kind.contains("track", true) && items.isNotEmpty()) {
                        for (item in items) {
                            if (results.size >= LIMIT) break
                            val title = item.value("title") ?: continue
                            val artist = item.value("artistName")
                                ?: item.optJSONArray("subtitleLinks")?.optJSONObject(0)?.value("title") ?: headerArtist
                            results += Wanted(title, artist, item.optLong("duration").takeIf { it > 0 })
                        }
                    } else {
                        node.keys().forEach { scan(node.opt(it)) }
                    }
                }
            }
        }
        scan(org.json.JSONTokener(json).nextValue())
        if (results.isEmpty() && link.kind == "song") {
            val og = Regex("""<meta[^>]+property=["']og:title["'][^>]+content=["']([^"']+)""").find(html)
            og?.groupValues?.get(1)?.let { results += Wanted(it.substringBefore(" - "), headerArtist) }
        }
        return results
    }

    private fun deezer(link: Link): List<Wanted> {
        fun track(item: JSONObject): Wanted? {
            val title = item.value("title") ?: return null
            return Wanted(title, item.optJSONObject("artist")?.value("name").orEmpty(),
                item.optLong("duration").takeIf { it > 0 }?.times(1000))
        }
        val path = "https://api.deezer.com/${link.kind}/${link.id}"
        if (link.kind == "track") return listOfNotNull(track(JSONObject(get(path.toHttpUrl(), "Deezer"))))
        var page: HttpUrl? = "$path/tracks?limit=100".toHttpUrl()
        val seen = mutableSetOf<HttpUrl>()
        val tracks = mutableListOf<Wanted>()
        while (page != null && tracks.size < LIMIT && seen.size < 10 && seen.add(page)) {
            val root = JSONObject(get(page, "Deezer"))
            if (root.has("error")) throw SourceException("Deezer не показал список. Проверь публичность плейлиста.")
            tracks += root.optJSONArray("data").objects().mapNotNull(::track)
            page = root.value("next")?.toHttpUrlOrNull()?.takeIf {
                it.isHttps && it.host == "api.deezer.com" && it.username.isEmpty() && it.password.isEmpty()
            }
        }
        return tracks.take(LIMIT)
    }

    private fun get(url: HttpUrl, source: String) = SourceHttp.text(
        Request.Builder().url(url).header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0 Safari/537.36").build(),
        source, publicHttp,
    )

    private fun embedded(html: String, id: String): String? =
        Regex("""<script\b(?=[^>]*\bid=["']$id["'])[^>]*>(.*?)</script>""", RegexOption.DOT_MATCHES_ALL)
            .find(html)?.groupValues?.get(1)

    companion object {
        const val LIMIT = 500
        private val publicHttp = SourceHttp.client.newBuilder().followRedirects(true).followSslRedirects(false).build()
        private val idPattern = Regex("[A-Za-z0-9._-]{1,120}")
        private val numeric = Regex("[0-9]+")

        fun parseLink(input: String): Link? {
            val url = input.trim().toHttpUrlOrNull() ?: return null
            if (url.username.isNotEmpty() || url.password.isNotEmpty() || url.port !in setOf(80, 443)) return null
            val host = url.host.removePrefix("www.")
            val segments = url.pathSegments.filter(String::isNotEmpty)
            fun make(provider: Provider, kind: String, id: String?) =
                id?.let { Link(provider, kind, it, url.newBuilder().scheme("https").port(443).build()) }
            return when (host) {
                "youtube.com", "music.youtube.com", "m.youtube.com", "youtu.be" -> {
                    val playlist = url.queryParameter("list")?.takeIf { it.matches(Regex("[A-Za-z0-9_-]{2,100}")) }
                    val video = url.queryParameter("v") ?: when {
                        host == "youtu.be" -> segments.firstOrNull()
                        segments.firstOrNull() in setOf("shorts", "embed") -> segments.getOrNull(1)
                        else -> null
                    }
                    if (playlist != null) make(Provider.YouTube, "playlist", playlist)
                    else make(Provider.YouTube, "track", video?.takeIf(YtmParser::isVideoId))
                }
                "open.spotify.com", "play.spotify.com" -> {
                    val parts = segments.dropWhile { it.startsWith("intl-") || it == "embed" }
                    val type = parts.firstOrNull()?.takeIf { it in setOf("playlist", "album", "track") } ?: return null
                    make(Provider.Spotify, type, parts.getOrNull(1)?.takeIf { it.matches(Regex("[A-Za-z0-9]+")) })
                }
                "deezer.com" -> {
                    val parts = segments.dropWhile { it.length == 2 }
                    val type = parts.firstOrNull()?.takeIf { it in setOf("playlist", "album", "track") } ?: return null
                    make(Provider.Deezer, type, parts.getOrNull(1)?.takeIf(numeric::matches))
                }
                "music.yandex.ru", "music.yandex.com", "music.yandex.kz", "music.yandex.by", "music.yandex.uz" -> when {
                    segments.getOrNull(2) == "playlists" && segments.firstOrNull() == "users" -> {
                        val owner = segments[1].takeIf(idPattern::matches) ?: return null
                        val kind = segments.getOrNull(3)?.takeIf(numeric::matches) ?: return null
                        make(Provider.Yandex, "user", "$owner:$kind")
                    }
                    segments.getOrNull(2) == "track" && segments.firstOrNull() == "album" ->
                        make(Provider.Yandex, "track", segments.getOrNull(3)?.takeIf(numeric::matches))
                    segments.firstOrNull() == "playlists" -> make(Provider.Yandex, "playlist", segments.getOrNull(1)?.takeIf(idPattern::matches))
                    segments.firstOrNull() in setOf("album", "track") ->
                        make(Provider.Yandex, segments[0], segments.getOrNull(1)?.takeIf(numeric::matches))
                    else -> null
                }
                "music.apple.com", "itunes.apple.com" -> {
                    val type = segments.getOrNull(1)?.takeIf { it in setOf("playlist", "album", "song") } ?: return null
                    make(Provider.AppleMusic, type, segments.lastOrNull()?.takeIf(idPattern::matches))
                }
                else -> null
            }
        }

        fun parseText(raw: String): List<Wanted> {
            val text = raw.removePrefix("\uFEFF").trim()
            val separators = listOf(',', ';', '\t')
            for (separator in separators) {
                val rows = csv(text, separator)
                val headings = rows.firstOrNull()?.map { it.trim().lowercase() }.orEmpty()
                val title = headings.indexOfFirst { it in setOf("track name", "track title", "title", "track", "name", "название", "трек") }
                if (title < 0 || headings.size < 2) continue
                val artist = headings.indexOfFirst { it in setOf("artist", "artists", "artist name", "artist name(s)", "исполнитель") }
                val duration = headings.indexOfFirst { it in setOf("duration (ms)", "duration_ms", "duration ms") }
                return rows.drop(1).mapNotNull { row ->
                    val name = row.getOrNull(title)?.trim()?.takeIf(String::isNotEmpty) ?: return@mapNotNull null
                    Wanted(name, row.getOrNull(artist)?.trim().orEmpty(), row.getOrNull(duration)?.trim()?.toLongOrNull()?.takeIf { it > 0 })
                }
            }
            return text.lineSequence().mapNotNull { line ->
                val trimmed = line.trim().replaceFirst(Regex("""^\d+[.)]\s+"""), "")
                if (trimmed.isEmpty()) return@mapNotNull null
                val parts = trimmed.split(Regex("""\s+[-–—]\s+"""), limit = 2)
                if (parts.size == 2) Wanted(parts[1], parts[0]) else Wanted(trimmed)
            }.toList()
        }

        private fun csv(text: String, delimiter: Char): List<List<String>> {
            val rows = mutableListOf<List<String>>()
            val row = mutableListOf<String>()
            val field = StringBuilder()
            var quoted = false
            var index = 0
            fun endField() { row.add(field.toString()); field.clear() }
            fun endRow() { endField(); rows.add(row.toList()); row.clear() }
            while (index < text.length) {
                val ch = text[index++]
                when {
                    quoted && ch == '"' && text.getOrNull(index) == '"' -> { field.append('"'); index++ }
                    ch == '"' && (quoted || field.isEmpty()) -> quoted = !quoted
                    !quoted && ch == delimiter -> endField()
                    !quoted && (ch == '\r' || ch == '\n') -> {
                        if (ch == '\r' && text.getOrNull(index) == '\n') index++
                        endRow()
                    }
                    else -> field.append(ch)
                }
            }
            endRow()
            return rows
        }

        fun matchScore(wanted: Wanted, title: String, artist: String, duration: Long?): Int {
            fun normalize(text: String) = text.lowercase().replace('ё', 'е')
                .replace(Regex("""[^\p{L}\p{N}]+"""), " ").trim()
            val expected = normalize(wanted.title)
            val actual = normalize(title)
            if (expected.isBlank() || !(actual == expected || actual.startsWith("$expected "))) return 0
            val credited = normalize(wanted.artist.substringBefore(';').substringBefore(", "))
            val knownArtist = normalize(artist)
            if (credited.isNotEmpty() && !(" $knownArtist ").contains(" $credited ")) return 0
            val delta = if (wanted.durationMs != null && duration != null) abs(wanted.durationMs - duration) else null
            if (delta != null && delta > 20_000) return 0
            return (if (actual == expected) 8 else 4) + (if (credited.isNotEmpty()) 2 else 0) +
                (if (delta != null && delta < 4_000) 1 else 0)
        }
    }
}
