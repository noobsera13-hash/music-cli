package com.musiccli.android.playback

import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.media3.common.Player
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.session.SessionCommand
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

internal data class SleepTimerState(val untilElapsedMs: Long? = null, val endOfTrack: Boolean = false)

@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
internal class SleepTimer(private val player: ExoPlayer) : Player.Listener {
    private val handler = Handler(Looper.getMainLooper())
    private val expire = Runnable { player.pause(); clear() }

    init { player.addListener(this) }

    fun schedule(minutes: Int) {
        clear()
        when {
            minutes == END_OF_TRACK && player.mediaItemCount > 0 -> {
                player.pauseAtEndOfMediaItems = true
                state.value = SleepTimerState(endOfTrack = true)
            }
            minutes in ALLOWED_MINUTES -> {
                val duration = minutes * 60_000L
                state.value = SleepTimerState(untilElapsedMs = SystemClock.elapsedRealtime() + duration)
                handler.postDelayed(expire, duration)
            }
        }
    }

    override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
        if (state.value.endOfTrack && reason == Player.PLAY_WHEN_READY_CHANGE_REASON_END_OF_MEDIA_ITEM) clear()
    }

    override fun onPlaybackStateChanged(playbackState: Int) {
        if (state.value.endOfTrack && playbackState == Player.STATE_ENDED) {
            player.pause()
            clear()
        }
    }

    override fun onTimelineChanged(timeline: androidx.media3.common.Timeline, reason: Int) {
        if (timeline.isEmpty && state.value.endOfTrack) clear()
    }

    fun close() { clear(); player.removeListener(this) }

    private fun clear() {
        handler.removeCallbacks(expire)
        player.pauseAtEndOfMediaItems = false
        state.value = SleepTimerState()
    }

    companion object {
        const val END_OF_TRACK = -1
        const val MINUTES_KEY = "minutes"
        val ALLOWED_MINUTES = setOf(15, 30, 45, 60)
        val COMMAND = SessionCommand("com.musiccli.android.sleep", Bundle.EMPTY)
        private val state = MutableStateFlow(SleepTimerState())
        val status = state.asStateFlow()
    }
}
