package com.musiccli.android

import android.content.Context
import android.net.Uri
import com.musiccli.android.accounts.AccountProvider
import com.musiccli.android.accounts.SecureAccountStore
import com.musiccli.android.accounts.YandexDeviceLogin
import com.musiccli.android.library.LocalTrack
import com.musiccli.android.library.OfflineSaver
import com.musiccli.android.library.PlaylistImporter
import com.musiccli.android.lyrics.LyricsRepository
import com.musiccli.android.playback.PlaybackService
import com.musiccli.android.playback.PlayerController
import com.musiccli.android.playback.PlayingTrack
import com.musiccli.android.playback.QueueTrack
import com.musiccli.android.playback.StreamResolver
import com.musiccli.android.playback.toQueueTrack
import com.musiccli.android.sources.RadioRepository
import com.musiccli.android.sources.RadioStation
import com.musiccli.android.sources.SourceException
import com.musiccli.android.sources.SourcePlaylist
import com.musiccli.android.sources.SourceTrack
import com.musiccli.android.sources.StreamingSource
import com.musiccli.android.ytm.YtmException
import com.musiccli.android.ytm.YtmSession
import java.security.MessageDigest
import kotlin.coroutines.coroutineContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

internal enum class CoverMode(val label: String) {
    Hd("HD"), Ascii("ASCII"), Pixel("Pixel"), Cassette("Кассета"), Bars("Спектр"), Spikes("Шипы"), Plasma("Плазма"),
}
internal enum class StreamPage(val label: String) { Yandex("Яндекс"), Vk("VK"), Radio("Радио"), Import("Импорт") }
internal enum class CatalogAction { Search, Collection, Playlists, Recommendations, OpenPlaylist }

internal data class CatalogState(
    val page: StreamPage = StreamPage.Yandex,
    val query: String = "",
    val tracks: List<SourceTrack> = emptyList(),
    val playlists: List<SourcePlaylist> = emptyList(),
    val loading: Boolean = false,
    val submitted: Boolean = false,
    val error: String? = null,
)
internal data class AccountsState(
    val signedIn: Set<AccountProvider> = emptySet(),
    val busy: AccountProvider? = null,
    val error: String? = null,
    val deviceCode: String? = null,
)
internal data class ImportState(
    val tracks: List<QueueTrack> = emptyList(),
    val missing: Int = 0,
    val processed: Int = 0,
    val total: Int = 0,
    val loading: Boolean = false,
    val error: String? = null,
)
internal data class PlayerPreferences(val retro: Boolean = false, val coverMode: CoverMode = CoverMode.Hd, val coverRevision: Int = 0)

internal class MobileFeatures(
    private val context: Context,
    private val scope: CoroutineScope,
    private val accounts: SecureAccountStore,
    private val player: PlayerController,
    private val localTracks: () -> List<LocalTrack>,
) {
    val streams = StreamResolver(accounts)
    val lyrics = LyricsRepository(context)
    private val radio = RadioRepository(context)
    private val importer = PlaylistImporter(streams.youtube, streams.yandex)
    private val offline = OfflineSaver(context, streams)
    private val prefs = context.getSharedPreferences("player_settings", Context.MODE_PRIVATE)

    private val accountState = MutableStateFlow(AccountsState())
    val account = accountState.asStateFlow()
    private val catalogState = MutableStateFlow(CatalogState())
    val catalog = catalogState.asStateFlow()
    private val stationState = MutableStateFlow(radio.stations())
    val stations = stationState.asStateFlow()
    private val importing = MutableStateFlow(ImportState())
    val importState = importing.asStateFlow()
    private val preferenceState = MutableStateFlow(PlayerPreferences(
        prefs.getBoolean("retro", false), CoverMode.entries.firstOrNull { it.name == prefs.getString("cover_mode", null) } ?: CoverMode.Hd,
    ))
    val preferences = preferenceState.asStateFlow()
    private val statusMessage = MutableStateFlow<String?>(null)
    val message = statusMessage.asStateFlow()
    private var catalogJob: Job? = null
    private var importJob: Job? = null
    private var accountJob: Job? = null
    private var saveJob: Job? = null

    init {
        scope.launch {
            val signed = withContext(Dispatchers.IO) { AccountProvider.entries.filter { accounts.credential(it) != null }.toSet() }
            accountState.update { it.copy(signedIn = it.signedIn + signed) }
        }
    }

    fun setPage(page: StreamPage) {
        if (catalogState.value.page == page) return
        catalogJob?.cancel()
        catalogState.value = CatalogState(page = page)
    }

    fun setQuery(query: String) { catalogState.update { it.copy(query = query) } }

    fun loadCatalog(action: CatalogAction, playlist: SourcePlaylist? = null) {
        val state = catalogState.value
        val source = provider(state.page) ?: return
        if (action == CatalogAction.Search && state.query.isBlank()) return
        catalogJob?.cancel()
        catalogState.update { it.copy(loading = true, submitted = true, tracks = emptyList(), playlists = emptyList(), error = null) }
        catalogJob = scope.launch {
            try {
                val (tracks, playlists) = withContext(Dispatchers.IO) {
                    when (action) {
                        CatalogAction.Search -> source.search(state.query.trim()) to emptyList()
                        CatalogAction.Collection -> source.collection() to emptyList()
                        CatalogAction.Playlists -> emptyList<SourceTrack>() to source.playlists()
                        CatalogAction.Recommendations -> source.recommendations() to emptyList()
                        CatalogAction.OpenPlaylist -> source.playlist(checkNotNull(playlist).id) to emptyList()
                    }
                }
                catalogState.update { it.copy(loading = false, tracks = tracks, playlists = playlists) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                catalogState.update { it.copy(loading = false, error = publicError(e, "Не удалось загрузить каталог. Проверь соединение.")) }
            }
        }
    }

    fun playCatalog(index: Int) {
        val state = catalogState.value
        val source = provider(state.page) ?: return
        if (state.tracks.getOrNull(index)?.available != true) return
        val start = state.tracks.take(index).count { it.available }
        player.playQueue(state.tracks.filter { it.available }.map { it.toQueueTrack(source) }, start)
    }

    fun addStation(name: String, url: String): String? = try {
        radio.add(name, url)
        stationState.value = radio.stations()
        null
    } catch (e: Exception) {
        publicError(e, "Не удалось сохранить станцию.")
    }

    private fun provider(page: StreamPage): StreamingSource? = when (page) {
        StreamPage.Yandex -> streams.yandex
        StreamPage.Vk -> streams.vk
        else -> null
    }

    fun signIn(provider: AccountProvider, input: String, after: () -> Unit = {}) =
        changeAccount(provider, after) {
            val credential = if (provider == AccountProvider.YouTube) {
                YtmSession.parse(input.trim())?.cookieHeader()
                    ?: throw SourceException("В этой строке нет cookie активной сессии YouTube Music.")
            } else {
                input.trim().takeIf { it.isNotEmpty() && it.all { c -> c.code in 0x21..0x7e } }
                    ?: throw SourceException("Вставь токен доступа.")
            }
            storeValidated(provider, credential)
            true
        }

    fun yandexDeviceLogin(id: String, secret: String, after: () -> Unit) = changeAccount(AccountProvider.Yandex, after) {
        if (id.isBlank() || secret.isBlank()) throw SourceException("Введи Client ID и секрет своего OAuth-приложения.")
        val token = YandexDeviceLogin(id.trim(), secret.trim()).authorize { code ->
            accountState.update { it.copy(deviceCode = code) }
        }
        storeValidated(AccountProvider.Yandex, token)
        true
    }

    private suspend fun storeValidated(provider: AccountProvider, credential: String) = withContext(Dispatchers.IO) {
        when (provider) {
            AccountProvider.Yandex -> streams.yandex.validate(credential)
            AccountProvider.Vk -> streams.vk.validate(credential)
            AccountProvider.YouTube -> streams.youtube.validateSession(credential)
        }
        coroutineContext.ensureActive()
        accounts.save(provider, credential)
    }

    fun logout(provider: AccountProvider) = changeAccount(provider) {
        withContext(Dispatchers.IO) { accounts.logout(provider) }
        player.stopIfSource(if (provider == AccountProvider.YouTube) "YTM" else provider.label)
        false
    }

    fun cancelAccount() {
        if (accountState.value.deviceCode == null) return
        accountJob?.cancel()
    }

    private fun changeAccount(provider: AccountProvider, after: () -> Unit = {}, change: suspend () -> Boolean) {
        if (accountJob?.isActive == true) return
        accountState.update { it.copy(busy = provider, error = null, deviceCode = null) }
        accountJob = scope.launch {
            try {
                val signedIn = change()
                PlaybackService.accountsChanged()
                accountState.update { it.copy(signedIn = if (signedIn) it.signedIn + provider else it.signedIn - provider) }
                after()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                accountState.update { it.copy(error = publicError(e, "Не удалось обновить аккаунт.")) }
            } finally {
                accountState.update { it.copy(busy = null, deviceCode = null) }
            }
        }
    }

    fun import(input: String, file: Uri? = null) {
        importJob?.cancel()
        importing.value = ImportState(loading = true)
        val local = localTracks()
        importJob = scope.launch {
            try {
                val result = withContext(Dispatchers.IO) {
                    val text = file?.let(::readTracklist) ?: input
                    val list = importer.read(text)
                    if (list.youtube.isNotEmpty()) return@withContext ImportState(tracks = list.youtube.map { it.toQueueTrack() })
                    if (list.requested.isEmpty()) throw SourceException("В списке нет треков.")
                    val queue = mutableListOf<QueueTrack>()
                    var missing = 0
                    for ((index, wanted) in list.requested.withIndex()) {
                        coroutineContext.ensureActive()
                        val downloaded = local.map { it to PlaylistImporter.matchScore(wanted, it.title, it.artist, it.durationMs) }
                            .maxByOrNull { it.second }?.takeIf { it.second > 0 }?.first
                        val match = downloaded?.toQueueTrack() ?: run {
                            val query = listOf(wanted.artist, wanted.title).filter(String::isNotBlank).joinToString(" ")
                            val candidates = try {
                                streams.youtube.search(query)
                            } catch (e: YtmException) {
                                if (index == 0 || e.failure == com.musiccli.android.ytm.YtmFailure.NETWORK_ERROR) throw e
                                emptyList()
                            }
                            candidates.map { it to PlaylistImporter.matchScore(wanted, it.title, it.artist, it.durationMs) }
                                .maxByOrNull { it.second }?.takeIf { it.second > 0 }?.first?.toQueueTrack()
                        }
                        if (match == null) missing++ else queue += match
                        importing.update { it.copy(processed = index + 1, total = list.requested.size) }
                    }
                    ImportState(tracks = queue, missing = missing)
                }
                importing.value = result
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                importing.value = ImportState(error = publicError(e, "Не удалось импортировать список. Проверь ссылку и сеть."))
            }
        }
    }

    private fun readTracklist(file: Uri): String {
        val bytes = context.contentResolver.openInputStream(file)?.use { input ->
            val buffer = ByteArray(1_048_577)
            var size = 0
            while (size < buffer.size) {
                val n = input.read(buffer, size, buffer.size - size)
                if (n < 0) break
                size += n
            }
            if (size == buffer.size) throw SourceException("Файл списка больше 1 МБ.")
            buffer.copyOf(size)
        } ?: throw SourceException("Не удалось открыть список.")
        return bytes.decodeToString()
    }

    fun cancelImport() {
        importJob?.cancel()
        importing.value = ImportState()
    }

    fun setRetro(retro: Boolean) {
        prefs.edit().putBoolean("retro", retro).apply()
        preferenceState.update { it.copy(retro = retro) }
    }

    fun setCoverMode(mode: CoverMode) {
        prefs.edit().putString("cover_mode", mode.name).apply()
        preferenceState.update { it.copy(coverMode = mode) }
    }

    fun customCover(track: PlayingTrack): Uri? = prefs.getString(coverKey(track), null)?.let(Uri::parse)

    fun setCustomCover(track: PlayingTrack, uri: Uri?) {
        val key = coverKey(track)
        try {
            if (uri != null) {
                context.contentResolver.takePersistableUriPermission(uri, android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
                prefs.edit().putString(key, uri.toString()).apply()
            } else {
                prefs.edit().remove(key).apply()
            }
            preferenceState.update { it.copy(coverRevision = it.coverRevision + 1) }
        } catch (_: Exception) {
            statusMessage.value = "Не удалось сохранить доступ к обложке."
        }
    }

    private fun coverKey(track: PlayingTrack) = "cover_" +
        MessageDigest.getInstance("SHA-256").digest(track.uri.toString().toByteArray()).joinToString("") { "%02x".format(it) }

    fun saveTrack(track: PlayingTrack, legacyFolder: Uri? = null, onSaved: () -> Unit) {
        if (saveJob?.isActive == true) return
        statusMessage.value = "Сохраняю аудио…"
        saveJob = scope.launch {
            try {
                val name = withContext(Dispatchers.IO) { offline.save(track, legacyFolder, coroutineContext) }
                statusMessage.value = "Сохранён файл $name"
                onSaved()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                statusMessage.value = publicError(e, "Не удалось сохранить аудио.")
            }
        }
    }

    fun dismissMessage() { statusMessage.value = null }

    private fun publicError(error: Exception, fallback: String) =
        if (error is SourceException || error is YtmException) error.message ?: fallback else fallback
}
