package com.musiccli.android.playback

import android.net.Uri
import com.musiccli.android.accounts.AccountProvider
import com.musiccli.android.accounts.SecureAccountStore
import com.musiccli.android.sources.ResolvedStream
import com.musiccli.android.sources.SourceException
import com.musiccli.android.sources.VkMusicClient
import com.musiccli.android.sources.YandexMusicClient
import com.musiccli.android.ytm.YtmClient

internal class StreamResolver(private val accounts: SecureAccountStore) {
    val youtube = YtmClient { accounts.credential(AccountProvider.YouTube) }
    val yandex = YandexMusicClient({ accounts.credential(AccountProvider.Yandex) })
    val vk = VkMusicClient({ accounts.credential(AccountProvider.Vk) })

    fun provider(uri: Uri): AccountProvider? = when (uri.scheme) {
        QueueTrack.YTM_SCHEME -> AccountProvider.YouTube
        yandex.scheme -> AccountProvider.Yandex
        vk.scheme -> AccountProvider.Vk
        else -> null
    }

    fun resolve(uri: Uri): ResolvedStream {
        val id = uri.lastPathSegment ?: throw SourceException("У трека нет идентификатора.")
        return when (provider(uri)) {
            AccountProvider.YouTube -> youtube.resolve(id).let { ResolvedStream(it.url, it.mimeType) }
            AccountProvider.Yandex -> yandex.resolve(id)
            AccountProvider.Vk -> vk.resolve(id)
            null -> throw SourceException("Этот источник не предоставляет отдельный аудиофайл.")
        }
    }
}
