@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.musiccli.android.playback

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import android.util.LruCache
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.PlaybackException
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.audio.AudioSink
import androidx.media3.exoplayer.audio.DefaultAudioSink
import androidx.media3.datasource.DefaultDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.media3.datasource.ResolvingDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy.LoadErrorInfo
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import android.os.Bundle
import java.io.IOException
import com.musiccli.android.accounts.SecureAccountStore
import com.musiccli.android.sources.HLS_MIME
import com.musiccli.android.sources.SourceException
import com.musiccli.android.ytm.YtmFailure
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import com.musiccli.android.MainActivity
import com.musiccli.android.ytm.YtmException

class PlaybackService : MediaSessionService() {
    private var session: MediaSession? = null
    private lateinit var resolver: StreamResolver
    private var sleepTimer: SleepTimer? = null
    private data class CachedStream(val uri: Uri, val hls: Boolean, val validUntil: Long)
    private class StreamTypeChanged(val hls: Boolean) : IOException()
    private val streams = LruCache<Uri, CachedStream>(24)

    internal data class Failure(val mediaId: String, val message: String, val type: YtmFailure? = null)

    internal companion object {
        @Volatile var failure: Failure? = null
            private set
        @Volatile private var accountRevision = 0

        @Synchronized fun accountsChanged() { accountRevision++ }
    }

    override fun onCreate() {
        super.onCreate()
        resolver = StreamResolver(SecureAccountStore.get(this))
        val dataSources = ResolvingDataSource.Factory(
            DefaultDataSource.Factory(this),
            ResolvingDataSource.Resolver { spec ->
                if (resolver.provider(spec.uri) == null) spec else spec.withUri(resolveStream(spec.uri))
            },
        )
        val loadPolicy = object : DefaultLoadErrorHandlingPolicy() {
            override fun getRetryDelayMsFor(loadErrorInfo: LoadErrorInfo): Long {
                val error = loadErrorInfo.exception
                if (error is StreamTypeChanged || error is SourceException ||
                    (error is YtmException && error.failure != YtmFailure.NETWORK_ERROR)) return C.TIME_UNSET
                val uri = loadErrorInfo.loadEventInfo.dataSpec.uri
                if (resolver.provider(uri) != null && error is HttpDataSource.InvalidResponseCodeException &&
                    error.responseCode in setOf(403, 410)
                ) {
                    streams.remove(uri)
                    if (loadErrorInfo.errorCount <= 2) return 300L * loadErrorInfo.errorCount
                }
                return super.getRetryDelayMsFor(loadErrorInfo)
            }
        }
        val renderers = object : DefaultRenderersFactory(this) {
            override fun buildAudioSink(context: Context, enableFloatOutput: Boolean,
                enableAudioTrackPlaybackParams: Boolean): AudioSink =
                DefaultAudioSink.Builder(context).setEnableFloatOutput(false)
                    .setEnableAudioTrackPlaybackParams(enableAudioTrackPlaybackParams)
                    .setAudioProcessors(arrayOf(SpectrumAudioProcessor())).build()
        }
        // Media3 ducks for transient duck requests, pauses for transient loss, and resumes on focus gain.
        val player = ExoPlayer.Builder(this, renderers)
            .setMediaSourceFactory(DefaultMediaSourceFactory(dataSources).setLoadErrorHandlingPolicy(loadPolicy))
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(),
                true,
            )
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()

        sleepTimer = SleepTimer(player)
        player.addListener(object : Player.Listener {
            private var triedFormat = false

            override fun onMediaItemTransition(mediaItem: MediaItem?, reason: Int) {
                triedFormat = false
                failure = null
                AudioSpectrum.reset()
            }

            override fun onPlaybackStateChanged(playbackState: Int) {
                if (playbackState == Player.STATE_READY || playbackState == Player.STATE_BUFFERING) failure = null
            }

            override fun onPlayerError(error: PlaybackException) {
                val item = player.currentMediaItem ?: return
                val causes = generateSequence<Throwable>(error) { it.cause }.toList()
                val retry = causes.filterIsInstance<StreamTypeChanged>().firstOrNull()
                if (retry != null && !triedFormat) {
                    val resume = player.playWhenReady
                    player.applicationLooper.let { loop ->
                        android.os.Handler(loop).post {
                            val index = player.currentMediaItemIndex
                            if (player.currentMediaItem?.mediaId != item.mediaId || player.playerError !== error) return@post
                            val uri = item.requestMetadata.mediaUri ?: return@post
                            val mime = if (retry.hls) HLS_MIME else null
                            val corrected = item.buildUpon().setUri(withStreamType(uri, mime)).setMimeType(mime).build()
                            player.replaceMediaItem(index, corrected)
                            triedFormat = true
                            player.prepare()
                            player.playWhenReady = resume
                        }
                    }
                    return
                }
                val ytm = causes.filterIsInstance<YtmException>().firstOrNull()
                val source = causes.filterIsInstance<SourceException>().firstOrNull()
                if (ytm != null) failure = Failure(item.mediaId, ytm.message ?: ytm.failure.message, ytm.failure)
                else if (source != null) failure = Failure(item.mediaId, source.message.orEmpty())
            }
        })

        val activity = Intent(this, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            .putExtra(MainActivity.OPEN_PLAYER, true)
        val sessionActivity = PendingIntent.getActivity(this, 0, activity, PendingIntent.FLAG_IMMUTABLE)
        session = MediaSession.Builder(this, player)
            .setSessionActivity(sessionActivity)
            .setCallback(SessionCallback())
            .build()
    }

    private var streamRevision = -1

    @Synchronized private fun resolveStream(uri: Uri): Uri {
        val revision = accountRevision
        if (streamRevision != revision) {
            streams.evictAll()
            streamRevision = revision
        }
        val cached = streams.get(uri)
        val stream = if (cached != null && cached.validUntil > SystemClock.elapsedRealtime()) cached else {
            val result = resolver.resolve(uri)
            if (accountRevision != revision) throw IOException("Аккаунт изменился. Повтори загрузку.")
            CachedStream(Uri.parse(result.url), result.mime == HLS_MIME, SystemClock.elapsedRealtime() + 120_000L)
                .also { streams.put(uri, it) }
        }
        if (stream.hls != (uri.fragment == "hls")) throw StreamTypeChanged(stream.hls)
        return stream.uri
    }

    private fun withStreamType(uri: Uri, mime: String?): Uri =
        if (resolver.provider(uri) == null) uri else uri.buildUpon().fragment(if (mime == HLS_MIME) "hls" else null).build()

    override fun onTaskRemoved(rootIntent: Intent?) {
        pauseAllPlayersAndStopSelf()
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = session

    override fun onDestroy() {
        sleepTimer?.close()
        sleepTimer = null
        failure = null
        AudioSpectrum.reset()
        session?.let {
            it.player.release()
            it.release()
        }
        session = null
        super.onDestroy()
    }

    private inner class SessionCallback : MediaSession.Callback {
        private fun isOwn(controller: MediaSession.ControllerInfo) =
            controller.packageName == packageName && controller.uid == applicationInfo.uid

        override fun onConnect(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): MediaSession.ConnectionResult {
            val result = MediaSession.ConnectionResult.AcceptedResultBuilder(session)
            if (!isOwn(controller)) {
                val commands = MediaSession.ConnectionResult.DEFAULT_PLAYER_COMMANDS.buildUpon()
                    .remove(Player.COMMAND_SET_MEDIA_ITEM)
                    .remove(Player.COMMAND_CHANGE_MEDIA_ITEMS)
                    .build()
                result.setAvailablePlayerCommands(commands)
            } else {
                result.setAvailableSessionCommands(
                    MediaSession.ConnectionResult.DEFAULT_SESSION_COMMANDS.buildUpon().add(SleepTimer.COMMAND).build(),
                )
            }
            return result.build()
        }

        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> {
            if (!isOwn(controller) || customCommand != SleepTimer.COMMAND) {
                return Futures.immediateFuture(SessionResult(SessionResult.RESULT_ERROR_PERMISSION_DENIED))
            }
            sleepTimer?.schedule(args.getInt(SleepTimer.MINUTES_KEY))
            return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
        }

        override fun onAddMediaItems(
            mediaSession: MediaSession,
            controller: MediaSession.ControllerInfo,
            mediaItems: List<MediaItem>,
        ): ListenableFuture<List<MediaItem>> {
            if (!isOwn(controller)) {
                return Futures.immediateFailedFuture(SecurityException("Only music-cli can load tracks."))
            }
            val playable = mediaItems.map { item ->
                val uri = item.requestMetadata.mediaUri
                if (uri == null) {
                    return Futures.immediateFailedFuture(IllegalArgumentException("Track URI is missing."))
                }
                val mime = item.mediaMetadata.extras?.getString(QueueTrack.MIME_KEY)
                item.buildUpon().setUri(withStreamType(uri, mime)).setMimeType(mime).build()
            }
            return Futures.immediateFuture(playable)
        }
    }
}
