package com.musiccli.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.media3.common.Player
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.musiccli.android.AccountsState
import com.musiccli.android.MainViewModel
import com.musiccli.android.accounts.AccountProvider
import com.musiccli.android.ytm.YtmFailure
import com.musiccli.android.playback.PlaybackState
import com.musiccli.android.playback.PlayerController
import kotlin.math.roundToInt
import kotlin.math.roundToLong
import kotlinx.coroutines.delay

@Composable
internal fun MiniPlayer(state: PlaybackState, player: PlayerController, openPlayer: () -> Unit) {
    val track = state.current
    Row(
        Modifier.fillMaxWidth().background(TerminalSurface).border(1.dp, TerminalBorder).padding(6.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(
            Modifier.weight(1f).heightIn(min = 48.dp)
                .clickable(role = Role.Button, onClickLabel = "Открыть плеер", onClick = openPlayer)
                .padding(start = 4.dp),
            verticalArrangement = Arrangement.Center,
        ) {
            Text(
                track?.title ?: "Ничего не играет",
                color = if (track == null) TerminalMuted else TerminalText,
                style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
            )
            val detail = when {
                state.error != null -> state.error
                state.buffering -> "Загружаю аудио…"
                track != null -> listOfNotNull(track.source, track.artist.ifBlank { null }).joinToString(" · ")
                !state.connected && state.connectionError == null -> "Подключаю плеер…"
                else -> null
            }
            if (!detail.isNullOrBlank()) {
                Text(
                    detail, color = if (state.error == null) TerminalMuted else TerminalAmber,
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = if (state.error == null) 1 else 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        TerminalButton(
            if (state.showPause) "❚❚" else "▶", player::togglePlay,
            enabled = track != null, description = if (state.showPause) "Пауза" else "Воспроизвести",
        )
        TerminalButton(">|", player::next, enabled = state.canNext, description = "Следующий трек")
    }
}

@Composable
internal fun PlayerScreen(state: PlaybackState, model: MainViewModel, accounts: AccountsState, openSignIn: () -> Unit) {
    val player = model.player
    val track = state.current
    if (track == null) {
        if (!state.connected && state.connectionError == null) {
            LoadingIndicator("Подключаю плеер…")
        } else if (state.connected) {
            StatusPanel("Очередь пуста. Выбери трек в медиатеке или в сервисах.")
        }
        return
    }

    val preferences by model.mobile.preferences.collectAsStateWithLifecycle()
    val artwork = remember(track.uri, preferences.coverRevision, track.artwork) { model.mobile.customCover(track) ?: track.artwork }
    val details = rememberAudioDetails(track, state)
    LazyColumn(
        Modifier.fillMaxSize(),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        if (state.error != null) {
            item {
                StatusPanel(state.error, TerminalAmber) {
                    TerminalButton("Повторить", player::retryTrack, Modifier.weight(1f))
                    if (track.source == "YTM") {
                        val signedIn = AccountProvider.YouTube in accounts.signedIn
                        val label = when {
                            !signedIn -> "Войти"
                            state.ytmFailure == YtmFailure.AGE_RESTRICTED -> "Сменить"
                            else -> "Аккаунт"
                        }
                        TerminalButton(label, openSignIn, Modifier.weight(1f), enabled = accounts.busy == null)
                        if (signedIn) TerminalButton("Выйти", { model.mobile.logout(AccountProvider.YouTube) },
                            Modifier.weight(1f), enabled = accounts.busy == null)
                    }
                }
            }
        } else if (state.buffering) {
            item { LoadingIndicator("Загружаю аудио…") }
        }
        item(key = "track_details") {
            Column(
                Modifier.fillMaxWidth().background(TerminalSurface)
                    .border(1.dp, TerminalBorder).padding(12.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                CoverVisual(preferences.coverMode, artwork, state.playing,
                    Modifier.widthIn(max = 220.dp).fillMaxWidth().aspectRatio(1f).border(1.dp, TerminalCyan))
                Text(
                    state.radioTitle ?: track.title, color = TerminalText, style = MaterialTheme.typography.titleLarge,
                    modifier = Modifier.fillMaxWidth().semantics { heading() },
                )
                val credits = listOfNotNull(track.artist.ifBlank { null }, track.album).joinToString(" · ")
                if (credits.isNotBlank()) {
                    Text(
                        credits, modifier = Modifier.fillMaxWidth(), color = TerminalMuted,
                        style = MaterialTheme.typography.bodyMedium,
                    )
                }
                val format = listOfNotNull(track.source, details.badge().ifBlank { null }).joinToString(" · ")
                if (format.isNotEmpty()) {
                    Text(
                        format, modifier = Modifier.align(Alignment.Start).border(1.dp, TerminalCyan)
                            .padding(horizontal = 8.dp, vertical = 4.dp),
                        color = TerminalCyan, style = MaterialTheme.typography.labelSmall,
                    )
                }
                SeekControls(state, player)
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TerminalButton("|<", player::previous, Modifier.weight(1f),
                        enabled = state.canPrevious, description = "Предыдущий трек")
                    TerminalButton(if (state.showPause) "❚❚" else "▶", player::togglePlay, Modifier.weight(1f),
                        description = if (state.showPause) "Пауза" else "Воспроизвести")
                    TerminalButton(">|", player::next, Modifier.weight(1f),
                        enabled = state.canNext, description = "Следующий трек")
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    val repeat = when (state.repeatMode) {
                        Player.REPEAT_MODE_ONE -> "Трек"
                        Player.REPEAT_MODE_ALL -> "Очередь"
                        else -> "Выкл"
                    }
                    TerminalButton(
                        "Повтор · $repeat", player::toggleRepeat, Modifier.weight(1f),
                        color = if (state.repeatMode == Player.REPEAT_MODE_OFF) TerminalMuted else TerminalGreen,
                    )
                    TerminalButton(
                        if (state.shuffle) "Случайно · Вкл" else "Случайно · Выкл",
                        player::toggleShuffle, Modifier.weight(1f),
                        color = if (state.shuffle) TerminalGreen else TerminalMuted,
                    )
                }
                PlayerExtras(model, track, details, state)
            }
        }
        item {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    "Очередь · ${state.queue.size}", color = TerminalCyan,
                    modifier = Modifier.weight(1f).padding(vertical = 4.dp).semantics { heading() },
                    style = MaterialTheme.typography.titleMedium,
                )
                TerminalButton("Очистить", player::clearQueue)
            }
        }
        itemsIndexed(state.queue) { index, queued ->
            val active = index == state.currentIndex
            Row(
                Modifier.fillMaxWidth().heightIn(min = 48.dp).background(TerminalSurface)
                    .border(1.dp, if (active) TerminalGreen else TerminalBorder)
                    .clickable(role = Role.Button) { player.playAt(index) }
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (active) Text("▶", color = TerminalGreen, style = MaterialTheme.typography.labelSmall)
                Column(Modifier.weight(1f)) {
                    Text(
                        queued.title, color = if (active) TerminalGreen else TerminalText,
                        style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis,
                    )
                    if (queued.artist.isNotBlank()) {
                        Text(
                            queued.artist, color = TerminalMuted, style = MaterialTheme.typography.bodySmall,
                            maxLines = 1, overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                TerminalButton("↑", { player.move(index, index - 1) }, enabled = index > 0, description = "Переместить выше")
                TerminalButton("↓", { player.move(index, index + 1) }, enabled = index < state.queue.lastIndex, description = "Переместить ниже")
                TerminalButton("×", { player.remove(index) }, description = "Убрать из очереди")
            }
        }
    }
}

@Composable
private fun SeekControls(state: PlaybackState, player: PlayerController) {
    var position by remember { mutableLongStateOf(state.positionMs) }
    var dragging by remember(state.currentIndex, state.current) { mutableStateOf(false) }
    var dragFraction by remember { mutableFloatStateOf(0f) }

    LaunchedEffect(state.currentIndex, state.current, state.playing, state.positionMs) {
        position = state.positionMs
        if (state.playing) {
            while (true) {
                position = player.positionMs()
                delay(250)
            }
        }
    }

    val duration = state.durationMs
    val fraction = if (dragging) dragFraction else if (duration > 0) {
        (position.toDouble() / duration).toFloat().coerceIn(0f, 1f)
    } else {
        0f
    }
    val shownMs = if (dragging) (duration.toDouble() * fraction).roundToLong() else position
    val length = 20
    val completed = (fraction * length).roundToInt()
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(clockText(shownMs), color = TerminalText, style = MaterialTheme.typography.labelSmall)
            Text(
                "[" + "━".repeat(completed) + "─".repeat(length - completed) + "]",
                color = TerminalCyan, style = MaterialTheme.typography.labelSmall, maxLines = 1,
                overflow = TextOverflow.Clip, modifier = Modifier.padding(horizontal = 4.dp).weight(1f, fill = false),
            )
            Text(
                if (duration > 0) clockText(duration) else "—:—",
                color = TerminalText, style = MaterialTheme.typography.labelSmall,
            )
        }
        Slider(
            value = fraction,
            onValueChange = {
                dragFraction = it
                dragging = true
            },
            onValueChangeFinished = {
                if (dragging) {
                    position = (duration.toDouble() * dragFraction).roundToLong()
                    player.seek(position)
                    dragging = false
                }
            },
            enabled = duration > 0 && state.canSeek,
            colors = SliderDefaults.colors(
                inactiveTrackColor = TerminalBorder,
                disabledInactiveTrackColor = TerminalBorder,
            ),
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Позиция воспроизведения" },
        )
    }
}
