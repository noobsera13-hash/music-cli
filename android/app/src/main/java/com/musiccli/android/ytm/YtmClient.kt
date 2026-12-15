package com.musiccli.android.ytm

import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlin.coroutines.resumeWithException
import kotlinx.coroutines.suspendCancellableCoroutine
import okhttp3.Call
import okhttp3.Callback
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.json.JSONException
import org.json.JSONObject

internal enum class YtmFailure(val message: String) {
    AUTH_REQUIRED("Для этого трека YouTube требует вход в аккаунт."),
    AGE_RESTRICTED("YouTube требует аккаунт с подтверждённым возрастом."),
    UNAVAILABLE("YouTube не предоставил доступный аудиопоток для этого трека."),
    NETWORK_ERROR("Не удалось связаться с YouTube Music. Проверь интернет."),
}

internal class YtmException(
    message: String,
    cause: Throwable? = null,
    val failure: YtmFailure = YtmFailure.UNAVAILABLE,
) : IOException(message, cause) {
    constructor(failure: YtmFailure, cause: Throwable? = null) : this(failure.message, cause, failure)
}

internal class YtmClient(private val cookies: () -> String? = { null }) {
    private data class Client(
        val name: String,
        val number: String,
        val version: String,
        val userAgent: String,
        val device: Map<String, Any> = emptyMap(),
    )

    private data class Attempt(
        val origin: String, val client: Client, val session: YtmSession? = null, val visitor: String? = null,
    )

    suspend fun search(query: String): List<YtmTrack> {
        val body = JSONObject().put("query", query).put("params", "EgWKAQIIAWoKEAkQChAFEAMQBA%3D%3D")
        val session = cookies()?.let(YtmSession::parse)
        val root = try {
            send(request(Attempt(MUSIC_ORIGIN, webRemix, session, guestVisitor.takeIf { session == null }), "search", body),
                rememberGuest = session == null)
        } catch (e: YtmException) {
            if (session == null || e.failure != YtmFailure.AUTH_REQUIRED) throw e
            send(request(Attempt(MUSIC_ORIGIN, webRemix, visitor = guestVisitor), "search", body), rememberGuest = true)
        }
        return YtmParser.searchResults(root)
    }

    suspend fun validateSession(cookieHeader: String) {
        val session = YtmSession.parse(cookieHeader) ?: throw YtmException(YtmFailure.AUTH_REQUIRED)
        val root = send(request(Attempt(MUSIC_ORIGIN, webRemix, session), "account/account_menu", JSONObject()))
        val loggedOut = root.optJSONObject("responseContext")
            ?.optJSONObject("mainAppWebResponseContext")?.optBoolean("loggedOut") == true
        if (loggedOut || !YtmParser.hasActiveAccount(root)) {
            throw YtmException("YouTube Music не подтвердил сессию. Войди снова.", failure = YtmFailure.AUTH_REQUIRED)
        }
    }

    suspend fun playlist(id: String): List<YtmTrack> {
        require(id.matches(Regex("[A-Za-z0-9_-]{2,100}")))
        val session = cookies()?.let(YtmSession::parse)
        val attempt = Attempt(MUSIC_ORIGIN, webRemix, session, guestVisitor.takeIf { session == null })
        val tracks = mutableListOf<YtmTrack>()
        val seen = mutableSetOf<String>()
        var continuation: String? = null
        do {
            val body = continuation?.let { JSONObject().put("continuation", it) }
                ?: JSONObject().put("browseId", "VL$id")
            val root = send(request(attempt, "browse", body), rememberGuest = session == null)
            tracks += YtmParser.searchResults(root, keepDuplicates = true)
            continuation = YtmParser.continuation(root)?.takeIf(seen::add)
        } while (continuation != null && seen.size < 10 && tracks.size < 500)
        return tracks.take(500)
    }

    // Runs on the Media3 loading thread. Only the Music origin receives signed credentials.
    fun resolve(videoId: String): YtmParser.Audio {
        if (!YtmParser.isVideoId(videoId)) throw YtmException("Некорректный ID трека YouTube Music.")
        val session = cookies()?.let(YtmSession::parse)
        val attempts = buildList {
            if (session != null) add(Attempt(MUSIC_ORIGIN, webRemix, session))
            add(Attempt(YOUTUBE_ORIGIN, androidVr))
            add(Attempt(YOUTUBE_ORIGIN, androidMusic))
            add(Attempt(MUSIC_ORIGIN, webRemix))
        }
        val errors = mutableListOf<YtmException>()
        for (attempt in attempts) {
            try {
                val profile = if (attempt.session == null) attempt.copy(visitor = anonymousVisitor()) else attempt
                val root = request(profile, "player", JSONObject().put("videoId", videoId)).execute().let(::read)
                if (attempt.session == null) rememberVisitor(root)
                YtmParser.audio(root)?.let { return it }
                errors += YtmException(YtmParser.playabilityError(root) ?: YtmFailure.UNAVAILABLE)
            } catch (e: IOException) {
                errors += asNetworkError(e)
                if (Thread.currentThread().isInterrupted) break
            }
        }
        // A signed-in response is authoritative if public fallbacks could not play the track.
        val firstSigned = errors.firstOrNull()?.takeIf { session != null && it.failure != YtmFailure.NETWORK_ERROR }
        throw firstSigned ?: errors.firstOrNull { it.failure == YtmFailure.AGE_RESTRICTED }
            ?: errors.firstOrNull { it.failure == YtmFailure.AUTH_REQUIRED }
            ?: errors.firstOrNull { it.failure == YtmFailure.UNAVAILABLE }
            ?: errors.lastOrNull() ?: YtmException(YtmFailure.NETWORK_ERROR)
    }

    // Reuse the anonymous visitor identity issued by the catalog, including after a cold deep link.
    private fun anonymousVisitor(): String? {
        guestVisitor?.let { return it }
        synchronized(visitorLock) {
            guestVisitor?.let { return it }
            val now = System.nanoTime()
            val last = visitorProbeAt
            if (last != null && now - last < TimeUnit.SECONDS.toNanos(30)) return null
            visitorProbeAt = now
            val profiles = listOf(Attempt(MUSIC_ORIGIN, webRemix) to "FEmusic_home",
                Attempt(YOUTUBE_ORIGIN, web) to "FEwhat_to_watch")
            for ((attempt, browseId) in profiles) {
                val response = runCatching {
                    request(attempt, "browse", JSONObject().put("browseId", browseId)).execute().let(::read)
                }.getOrNull()
                if (response != null) rememberVisitor(response)
                guestVisitor?.let { return it }
            }
        }
        return null
    }

    private fun rememberVisitor(root: JSONObject) {
        YtmParser.visitorData(root)?.let { guestVisitor = it }
    }

    private suspend fun send(call: Call, rememberGuest: Boolean = false): JSONObject = suspendCancellableCoroutine { continuation ->
        continuation.invokeOnCancellation { call.cancel() }
        call.enqueue(object : Callback {
            override fun onFailure(call: Call, e: IOException) {
                continuation.resumeWithException(asNetworkError(e))
            }

            override fun onResponse(call: Call, response: Response) {
                continuation.resumeWith(runCatching { read(response).also { if (rememberGuest) rememberVisitor(it) } })
            }
        })
    }

    private fun request(attempt: Attempt, endpoint: String, body: JSONObject): Call {
        val (origin, client, session, visitor) = attempt
        val context = JSONObject(client.device)
            .put("clientName", client.name).put("clientVersion", client.version).put("hl", "en")
        visitor?.let { context.put("visitorData", it) }
        body.put("context", JSONObject().put("client", context))
        return http.newCall(Request.Builder()
            .url("$origin/youtubei/v1/$endpoint?prettyPrint=false")
            .header("Origin", origin)
            .header("User-Agent", client.userAgent)
            .header("X-YouTube-Client-Name", client.number)
            .header("X-YouTube-Client-Version", client.version)
            .apply {
                visitor?.let { header("X-Goog-Visitor-Id", it) }
                session?.headers(origin)?.forEach { (name, value) -> header(name, value) }
            }
            .post(body.toString().toRequestBody(json))
            .build())
    }

    private fun read(response: Response): JSONObject = response.use {
        if (!it.isSuccessful) {
            val failure = when (it.code) {
                401 -> YtmFailure.AUTH_REQUIRED
                403, 404, 451 -> YtmFailure.UNAVAILABLE
                else -> YtmFailure.NETWORK_ERROR
            }
            throw YtmException("YouTube Music ответил HTTP ${it.code}. ${failure.message}", failure = failure)
        }
        val source = it.body?.source() ?: throw YtmException(YtmFailure.NETWORK_ERROR)
        try {
            if (source.request(8L * 1024 * 1024 + 1)) throw YtmException(YtmFailure.NETWORK_ERROR)
            val root = JSONObject(source.readUtf8())
            if (root.has("error")) throw YtmException(YtmFailure.NETWORK_ERROR)
            root
        } catch (e: JSONException) {
            throw YtmException(YtmFailure.NETWORK_ERROR, e)
        } catch (e: IOException) {
            throw asNetworkError(e)
        }
    }

    private fun asNetworkError(error: IOException) = error as? YtmException ?: YtmException(YtmFailure.NETWORK_ERROR, error)

    companion object {
        const val MUSIC_ORIGIN = "https://music.youtube.com"
        private const val YOUTUBE_ORIGIN = "https://www.youtube.com"
        private val json = "application/json; charset=utf-8".toMediaType()
        private val http = OkHttpClient.Builder().callTimeout(7, TimeUnit.SECONDS).followRedirects(false).build()

        private val visitorLock = Any()
        @Volatile private var guestVisitor: String? = null
        private var visitorProbeAt: Long? = null
        private val web = Client("WEB", "1", "2.20261201.00.00", "Mozilla/5.0")
        private val webRemix = Client("WEB_REMIX", "67", "1.20261125.01.00", "Mozilla/5.0")
        private val androidVr = Client(
            "ANDROID_VR", "28", "1.65.10",
            "com.google.android.apps.youtube.vr.oculus/1.65.10 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
            mapOf("deviceMake" to "Oculus", "deviceModel" to "Quest 3", "androidSdkVersion" to 32,
                "osName" to "Android", "osVersion" to "12L"),
        )
        private val androidMusic = Client(
            "ANDROID_MUSIC", "21", "7.27.52",
            "com.google.android.apps.youtube.music/7.27.52 (Linux; U; Android 14) gzip",
            mapOf("androidSdkVersion" to 34, "osName" to "Android", "osVersion" to "14"),
        )
    }
}
