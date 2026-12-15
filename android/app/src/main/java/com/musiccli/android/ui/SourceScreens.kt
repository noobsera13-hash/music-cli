package com.musiccli.android.ui

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.musiccli.android.CatalogAction
import com.musiccli.android.CatalogState
import com.musiccli.android.MainViewModel
import com.musiccli.android.StreamPage
import com.musiccli.android.accounts.AccountProvider

@Composable
internal fun SourcesScreen(model: MainViewModel, connected: Boolean, openAccount: (AccountProvider) -> Unit) {
    val mobile = model.mobile
    val state by mobile.catalog.collectAsStateWithLifecycle()
    val account by mobile.account.collectAsStateWithLifecycle()
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            StreamPage.entries.forEach { page ->
                TerminalButton(page.label, { mobile.setPage(page) }, Modifier.weight(1f),
                    color = if (state.page == page) TerminalGreen else TerminalMuted)
            }
        }
        when (state.page) {
            StreamPage.Radio -> RadioScreen(model, connected)
            StreamPage.Import -> ImportScreen(model, connected)
            StreamPage.Yandex, StreamPage.Vk -> {
                val provider = if (state.page == StreamPage.Yandex) AccountProvider.Yandex else AccountProvider.Vk
                CatalogScreen(model, state, connected, provider !in account.signedIn) { openAccount(provider) }
            }
        }
    }
}

@Composable
private fun CatalogScreen(
    model: MainViewModel, state: CatalogState, connected: Boolean, guest: Boolean, login: () -> Unit,
) {
    val mobile = model.mobile
    val focus = LocalFocusManager.current
    val submit = { focus.clearFocus(); mobile.loadCatalog(CatalogAction.Search) }
    val isYandex = state.page == StreamPage.Yandex
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (guest) {
            StatusPanel(if (isYandex) "Войди для «Моей волны» и личной медиатеки." else "Для каталога VK нужен токен с доступом к аудио.") {
                TerminalButton("Войти", login)
            }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            SearchField(state.query, mobile::setQuery, "Поиск треков", focus, Modifier.weight(1f), submit)
            TerminalButton("Найти", submit, enabled = state.query.isNotBlank() && !state.loading)
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            TerminalButton(if (isYandex) "Лайки" else "Мои аудио", { mobile.loadCatalog(CatalogAction.Collection) },
                Modifier.weight(1f), enabled = !guest)
            TerminalButton("Плейлисты", { mobile.loadCatalog(CatalogAction.Playlists) }, Modifier.weight(1f), enabled = !guest)
            TerminalButton(if (isYandex) "Моя волна" else "Для тебя", { mobile.loadCatalog(CatalogAction.Recommendations) },
                Modifier.weight(1f), enabled = !guest)
        }
        when {
            state.loading -> LoadingIndicator("Загружаю каталог…")
            state.error != null -> StatusPanel(state.error, TerminalAmber) { TerminalButton("Аккаунт", login) }
            state.tracks.isEmpty() && state.playlists.isEmpty() && state.submitted -> StatusPanel("Здесь пока нет треков.")
            else -> LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                itemsIndexed(state.playlists) { _, playlist ->
                    TerminalButton(playlist.title, { mobile.loadCatalog(CatalogAction.OpenPlaylist, playlist) }, Modifier.fillMaxWidth())
                }
                itemsIndexed(state.tracks) { index, track ->
                    TrackRow(track.title, track.artist, track.album, track.artwork, track.durationMs,
                        if (track.available) state.page.label else "Недоступен", connected && track.available) {
                        mobile.playCatalog(index)
                    }
                }
            }
        }
    }
}

@Composable
private fun RadioScreen(model: MainViewModel, connected: Boolean) {
    val stations by model.mobile.stations.collectAsStateWithLifecycle()
    var adding by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        TerminalButton("Добавить станцию", { adding = true })
        LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            itemsIndexed(stations, key = { _, station -> station.url }) { index, station ->
                TrackRow(station.name, "", null, null, null, "Радио", connected) {
                    model.player.playQueue(stations.map { it.toQueueTrack() }, index)
                }
            }
        }
    }
    if (adding) {
        var name by remember { mutableStateOf("") }
        var link by remember { mutableStateOf("") }
        var error by remember { mutableStateOf<String?>(null) }
        AlertDialog(
            onDismissRequest = { adding = false },
            title = { Text("Своя радиостанция") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    OutlinedTextField(name, { name = it }, label = { Text("Название") }, singleLine = true)
                    OutlinedTextField(link, { link = it }, label = { Text("HTTPS-поток") }, singleLine = true)
                    error?.let { Text(it, color = TerminalAmber) }
                }
            },
            confirmButton = { TerminalButton("Добавить", {
                error = model.mobile.addStation(name, link)
                if (error == null) adding = false
            }, enabled = name.isNotBlank() && link.isNotBlank()) },
            dismissButton = { TerminalButton("Отмена", { adding = false }) },
        )
    }
}

@Composable
private fun ImportScreen(model: MainViewModel, connected: Boolean) {
    val state by model.mobile.importState.collectAsStateWithLifecycle()
    val focus = LocalFocusManager.current
    var input by rememberSaveable { mutableStateOf("") }
    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        if (uri != null) model.mobile.import("", file = uri)
    }
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        OutlinedTextField(input, { input = it.take(96_000) }, Modifier.fillMaxWidth(),
            label = { Text("Ссылка, CSV или список треков") }, maxLines = 4, enabled = !state.loading)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TerminalButton("Импортировать", { focus.clearFocus(); model.mobile.import(input) },
                enabled = input.isNotBlank() && !state.loading)
            TerminalButton("Открыть файл", { pickFile.launch(arrayOf("text/*", "application/csv", "application/vnd.ms-excel")) },
                enabled = !state.loading)
        }
        if (state.loading) {
            LoadingIndicator(if (state.total > 0) "Сопоставляю ${state.processed} из ${state.total}…" else "Читаю список…")
            TerminalButton("Отменить", model.mobile::cancelImport)
        }
        state.error?.let { StatusPanel(it, TerminalAmber) }
        if (state.tracks.isNotEmpty() || state.missing > 0) {
            StatusPanel("Найдено ${state.tracks.size} · пропущено ${state.missing}") {
                TerminalButton("Слушать очередь", { model.player.playQueue(state.tracks, 0) }, enabled = connected && state.tracks.isNotEmpty())
            }
            LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                itemsIndexed(state.tracks) { index, track ->
                    TrackRow(track.title, track.artist, track.album, track.artwork, track.durationMs, track.source, connected) {
                        model.player.playQueue(state.tracks, index)
                    }
                }
            }
        }
    }
}
