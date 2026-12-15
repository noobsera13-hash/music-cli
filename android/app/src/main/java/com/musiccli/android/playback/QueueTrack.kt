@file:androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)

package com.musiccli.android.playback

import android.net.Uri
import android.os.Bundle
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import com.musiccli.android.library.LocalTrack
import com.musiccli.android.ytm.YtmTrack

internal data class QueueTrack(
    val uri: Uri,
    val title: String,
    val artist: String,
    val album: String?,
    val artwork: Uri?,
    val durationMs: Long?,
    val source: String,
    val format: String?,
    val mimeType: String? = null,
) {
    fun toMediaItem(): MediaItem = MediaItem.Builder()
        .setMediaId(uri.toString())
        .setRequestMetadata(MediaItem.RequestMetadata.Builder().setMediaUri(uri).build())
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(title)
                .setArtist(artist.ifBlank { null })
                .setAlbumTitle(album)
                .setArtworkUri(artwork)
                .setDurationMs(durationMs)
                .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
                .setIsPlayable(true)
                .setExtras(Bundle().apply {
                    putString(SOURCE_KEY, source)
                    putString(FORMAT_KEY, format)
                    putString(MIME_KEY, mimeType)
                })
                .build(),
        )
        .build()

    companion object {
        const val YTM_SCHEME = "ytm"
        const val SOURCE_KEY = "com.musiccli.android.source"
        const val FORMAT_KEY = "com.musiccli.android.format"
        const val MIME_KEY = "com.musiccli.android.mime"
    }
}

internal fun LocalTrack.toQueueTrack() = QueueTrack(
    uri, title, artist, album, artwork, durationMs, "LOCAL", format,
)

internal fun YtmTrack.toQueueTrack() = QueueTrack(
    Uri.Builder().scheme(QueueTrack.YTM_SCHEME).authority("track").appendPath(videoId).build(),
    title, artist, album, thumbnailUrl?.let(Uri::parse), durationMs, "YTM", null,
)
