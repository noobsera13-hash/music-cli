package com.musiccli.android

import com.musiccli.android.library.PlaylistImporter
import com.musiccli.android.library.PlaylistImporter.Provider
import com.musiccli.android.library.PlaylistImporter.Wanted
import org.junit.Assert.*
import org.junit.Test

class PlaylistImporterTest {
    @Test fun acceptsSupportedPublicLinkShapes() {
        val cases = listOf(
            Triple("https://open.spotify.com/intl-de/playlist/5F69Ab?si=xyz", Provider.Spotify, "5F69Ab"),
            Triple("https://www.deezer.com/en/playlist/1981", Provider.Deezer, "1981"),
            Triple("https://music.yandex.ru/users/test/playlists/42", Provider.Yandex, "test:42"),
            Triple("https://music.yandex.ru/playlists/1bb23a32-a52", Provider.Yandex, "1bb23a32-a52"),
            Triple("https://music.yandex.ru/album/74/track/12", Provider.Yandex, "12"),
            Triple("https://music.apple.com/us/playlist/demo/pl.u-01", Provider.AppleMusic, "pl.u-01"),
            Triple("https://music.youtube.com/playlist?list=PL0_19", Provider.YouTube, "PL0_19"),
            Triple("https://youtu.be/dQw4w9WgXcQ?t=1", Provider.YouTube, "dQw4w9WgXcQ"),
        )
        for ((input, provider, id) in cases) {
            val result = requireNotNull(PlaylistImporter.parseLink(input))
            assertEquals(input, provider, result.provider)
            assertEquals(input, id, result.id)
        }
    }

    @Test fun rejectsMismatchedHostOrIncompleteIdentifiers() {
        for (link in listOf("https://music.yandex.ru.evil/track/45", "https://open.spotify.com/playlist/",
            "https://x@youtUbe.com/playlist?list=PL3", "https://deezer.com/playlist/nope",
            "https://music.apple.com/us/artist/who/1", "https://youtu.be/short")) {
            assertNull(link, PlaylistImporter.parseLink(link))
        }
    }

    @Test fun parsesQuotedCsvAndDuration() {
        val csv = "\uFEFFTrack Name,Artist Name(s),Duration (ms)\r\n\"A, B\",\"O\"\"Neil\",123456\r\n\"Line\nBreak\",Band,2000"
        assertEquals(listOf(Wanted("A, B", "O\"Neil", 123456), Wanted("Line\nBreak", "Band", 2000)),
            PlaylistImporter.parseText(csv))
    }

    @Test fun parsesSemicolonTsvAndPlainLists() {
        assertEquals(listOf(Wanted("Трек", "Артист")), PlaylistImporter.parseText("Исполнитель;Название\nАртист;Трек"))
        assertEquals(listOf(Wanted("Track", "Artist")), PlaylistImporter.parseText("title\tartist\nTrack\tArtist"))
        assertEquals(listOf(Wanted("Track", "Artist"), Wanted("Another")),
            PlaylistImporter.parseText("1. Artist — Track\n\nAnother"))
    }

    @Test fun matchingRejectsWrongArtistOrLength() {
        val wanted = Wanted("Hello, World!", "Artist", 110_000)
        assertTrue(PlaylistImporter.matchScore(wanted, "Hello World", "Artist & Friend", 112_000) > 0)
        assertEquals(0, PlaylistImporter.matchScore(wanted, "Hello World", "Wrong Artist Band", 160_000))
        assertEquals(0, PlaylistImporter.matchScore(wanted, "Hello World", "Different", 110_000))
    }
}
