package com.musiccli.android.ui

import android.net.Uri
import android.os.Build
import android.os.SystemClock
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.musiccli.android.MainViewModel
import com.musiccli.android.library.LocalAudioDetails
import com.musiccli.android.lyrics.Lyrics
import com.musiccli.android.playback.AudioFormatInfo
import com.musiccli.android.playback.PlaybackState
import com.musiccli.android.playback.PlayingTrack
import com.musiccli.android.playback.QueueTrack
import com.musiccli.android.playback.SleepTimer
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

@Composable
internal fun rememberAudioDetails(track: PlayingTrack, state: PlaybackState): AudioFormatInfo {
    val context = LocalContext.current
    val local by produceState(AudioFormatInfo(), track.uri) {
        value = AudioFormatInfo()
        if (track.source == "LOCAL") value = withContext(Dispatchers.IO) { LocalAudioDetails.read(context, track.uri) }
    }
    return state.audioFormat.withFile(local).let { details ->
        if (details.container == null) details.copy(container = track.format) else details
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun PlayerExtras(model: MainViewModel, track: PlayingTrack, details: AudioFormatInfo, state: PlaybackState) {
    val mobile = model.mobile
    val preferences by mobile.preferences.collectAsStateWithLifecycle()
    val sleep by SleepTimer.status.collectAsStateWithLifecycle()
    var dialog by remember(track.uri) { mutableStateOf<String?>(null) }
    var folderTrack by remember { mutableStateOf<PlayingTrack?>(null) }
    var coverTrack by remember { mutableStateOf<PlayingTrack?>(null) }
    val cover = remember(track.uri, preferences.coverRevision) { mobile.customCover(track) }
    val pickCover = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        val pending = coverTrack
        coverTrack = null
        if (uri != null && pending != null) mobile.setCustomCover(pending, uri)
    }
    val folder = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        val pending = folderTrack
        folderTrack = null
        if (uri != null && pending != null) mobile.saveTrack(pending, uri, model::reloadLibrary)
    }

    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        TerminalButton("О файле", { dialog = "info" }, Modifier.weight(1f))
        TerminalButton("Текст", { dialog = "lyrics" }, Modifier.weight(1f), enabled = track.source != "Радио")
        TerminalButton("Ещё", { dialog = "more" }, Modifier.weight(1f))
    }

    when (dialog) {
        "info" -> ModalBottomSheet(onDismissRequest = { dialog = null }) {
            Column(Modifier.fillMaxWidth().padding(20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("О файле", style = MaterialTheme.typography.titleLarge)
                Text(track.title, color = TerminalGreen)
                val entries = listOf(
                    "Источник" to track.source, "Кодек" to details.codec, "Битрейт" to details.bitrateText,
                    "Частота" to details.sampleRateText, "Разрядность" to details.depthText, "Каналы" to details.channelsText,
                    "Контейнер" to details.container, "Файл" to details.filename, "Размер" to details.fileBytes?.let { "$it байт" },
                )
                for ((label, value) in entries) {
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(label, Modifier.weight(.42f), color = TerminalMuted)
                        Text(value ?: "—", Modifier.weight(.58f))
                    }
                }
            }
        }
        "more" -> {
            val clock = sleep.untilElapsedMs
            var remaining by remember(clock) { mutableLongStateOf(0L) }
            LaunchedEffect(clock) {
                if (clock == null) return@LaunchedEffect
                do {
                    remaining = (clock - SystemClock.elapsedRealtime()).coerceAtLeast(0)
                    delay(1000)
                } while (remaining > 0)
            }
            AlertDialog(onDismissRequest = { dialog = null }, title = { Text("Настройки трека") }, text = {
                Column(Modifier.heightIn(max = 440.dp).verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    CoverModeChooser(preferences.coverMode, mobile::setCoverMode)
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        TerminalButton("Выбрать обложку", {
                            coverTrack = track
                            pickCover.launch(arrayOf("image/*"))
                        }, Modifier.weight(1f))
                        if (cover != null) TerminalButton("Сбросить", { mobile.setCustomCover(track, null) }, Modifier.weight(1f))
                    }
                    Text(when {
                        sleep.endOfTrack -> "Таймер · до конца трека"
                        clock != null -> "Таймер · ${clockText(remaining)}"
                        else -> "Таймер сна"
                    }, color = TerminalCyan)
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        SleepTimer.ALLOWED_MINUTES.forEach { mins ->
                            TerminalButton("$mins", { model.player.setSleepTimer(mins) }, Modifier.weight(1f))
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        TerminalButton("До конца", { model.player.setSleepTimer(SleepTimer.END_OF_TRACK) }, Modifier.weight(1f))
                        TerminalButton("Выкл.", { model.player.setSleepTimer(0) }, Modifier.weight(1f))
                    }
                    if (track.uri.scheme in setOf(QueueTrack.YTM_SCHEME, "ym", "vk")) {
                        TerminalButton("Сохранить в Music", {
                            if (Build.VERSION.SDK_INT >= 29) mobile.saveTrack(track, onSaved = model::reloadLibrary)
                            else {
                                folderTrack = track
                                folder.launch(null)
                            }
                            dialog = null
                        })
                    }
                }
            }, confirmButton = { TerminalButton("Готово", { dialog = null }) })
        }
        "lyrics" -> LyricsDialog(model, track, state) { dialog = null }
    }
}

private data class LyricsStatus(val lyrics: Lyrics? = null, val loading: Boolean = true, val error: String? = null)

@Composable
private fun LyricsDialog(model: MainViewModel, track: PlayingTrack, state: PlaybackState, dismiss: () -> Unit) {
    var zen by remember { mutableStateOf(false) }
    var file by remember { mutableStateOf<Uri?>(null) }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri -> if (uri != null) file = uri }
    val fetched by produceState(LyricsStatus(), track.uri, file) {
        value = LyricsStatus()
        value = try {
            val lyrics = withContext(Dispatchers.IO) {
                val document = file
                if (document != null) model.mobile.lyrics.readFile(document)
                else model.mobile.lyrics.load(track.uri, track.title, track.artist, track.album, state.durationMs)
            }
            LyricsStatus(lyrics, false)
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            LyricsStatus(loading = false, error = "Не удалось загрузить текст.")
        }
    }
    val lines = fetched.lyrics
    var position by remember { mutableLongStateOf(state.positionMs) }
    LaunchedEffect(state.playing, state.positionMs, lines) {
        position = state.positionMs
        if (state.playing && lines?.synced == true) {
            while (true) { position = model.player.positionMs(); delay(140) }
        }
    }
    val active = lines?.activeIndex(position) ?: -1
    val list = rememberLazyListState()
    LaunchedEffect(active, zen) {
        if (active >= 0) list.animateScrollToItem((active - 2).coerceAtLeast(0))
    }

    Dialog(dismiss, properties = DialogProperties(usePlatformDefaultWidth = !zen, decorFitsSystemWindows = !zen)) {
        Surface(if (zen) Modifier.fillMaxSize() else Modifier.fillMaxWidth()) {
            Column((if (zen) Modifier.safeDrawingPadding() else Modifier.heightIn(max = 520.dp)).padding(16.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(track.title, color = TerminalCyan, style = MaterialTheme.typography.titleLarge)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    TerminalButton(if (zen) "Обычный вид" else "Дзен", { zen = !zen })
                    if (!zen) TerminalButton("Открыть LRC", { pick.launch(arrayOf("*/*")) })
                    TerminalButton("Закрыть", dismiss)
                }
                when {
                    fetched.loading -> LoadingIndicator("Ищу текст…")
                    fetched.error != null -> StatusPanel(fetched.error ?: "", TerminalAmber)
                    lines == null -> StatusPanel("Текст не найден.")
                    else -> LazyColumn(Modifier.weight(1f, fill = zen), state = list) {
                        itemsIndexed(lines.lines) { index, line ->
                            val time = line.timestampMs
                            Text(line.text, Modifier.fillMaxWidth().clickable(enabled = time != null && state.canSeek) {
                                if (time != null) model.player.seek(time)
                            }.padding(vertical = 7.dp),
                                color = if (index == active) TerminalGreen else TerminalText,
                                style = if (zen) MaterialTheme.typography.headlineSmall else MaterialTheme.typography.bodyLarge)
                        }
                    }
                }
            }
        }
    }
}
