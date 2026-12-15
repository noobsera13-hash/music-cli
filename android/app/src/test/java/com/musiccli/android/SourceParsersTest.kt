package com.musiccli.android

import com.musiccli.android.sources.HLS_MIME
import com.musiccli.android.sources.VkMusicClient
import com.musiccli.android.sources.YandexMusicClient
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class SourceParsersTest {
    @Test fun yandexTrackReadsMetadata() {
        val track = requireNotNull(YandexMusicClient.parseTrack(JSONObject("""
            {"id": 13, "title":"Track","version":"Live","durationMs":123456,"available":true,
             "artists":[{"name":"A"},{"name":"B"}],"albums":[{"title":"Album","coverUri":"img.example/%%"}]}
        """)))
        assertEquals("13", track.id)
        assertEquals("Track (Live)", track.title)
        assertEquals("A, B", track.artist)
        assertEquals("Album", track.album)
        assertEquals("https://img.example/400x400", track.artwork)
        assertEquals(123456L, track.durationMs)
    }

    @Test fun yandexKeepsUnavailableTrackAndRejectsUnsupportedRecords() {
        val tracks = YandexMusicClient.parseTracks(JSONArray("""
            [{"id":1,"title":"Blocked","available":false},
             {"id":2,"title":"Premium","available":false,"availableForPremiumUsers":true},
             {"id":3,"title":"Book","type":"audiobook"}, {"id":"../4","title":"Bad"}, null]
        """))
        assertEquals(listOf("1", "2"), tracks.map { it.id })
        assertFalse(tracks[0].available)
        assertTrue(tracks[1].available)
    }

    @Test fun yandexDownloadMetadataCreatesHttpsUrl() {
        assertTrue(requireNotNull(YandexMusicClient.parseDownloadInfo(
            "<host>cdn.example</host><path>/song.mp3</path><s>seed</s><ts>139</ts>",
        )).matches(Regex("https://cdn\\.example/get-mp3/[a-f0-9]{32}/139/song\\.mp3")))
        assertNull(YandexMusicClient.parseDownloadInfo("<host>user@cdn.example</host><path>/song.mp3</path><s>s</s><ts>1</ts>"))
        assertNull(YandexMusicClient.parseDownloadInfo("<host>cdn.example</host>"))
    }

    @Test fun vkReadsMp3AndHlsAndOpaqueIdentifier() {
        val item = JSONObject("""{"owner_id":-90,"id":2,"access_key":"foo","artist":"Singer","title":"Song","duration":180,
            "url":"https://cdn.example/a.m3u8?x=3","album":{"title":"A","thumb":{"photo_300":"https://img.example/a"}}}""")
        val track = requireNotNull(VkMusicClient.parseTrack(item))
        assertEquals("-90_2_foo", track.id)
        assertEquals(180_000L, track.durationMs)
        assertEquals("Singer", track.artist)
        assertEquals("A", track.album)
        assertTrue(track.hls)
        assertEquals(HLS_MIME, VkMusicClient.parseStream(item)?.mime)
        assertEquals("audio/mpeg", VkMusicClient.parseStream(item.put("url", "https://cdn.example/a.mp3"))?.mime)
    }

    @Test fun vkRejectsRestrictedOrPlaceholderStreams() {
        val item = JSONObject("""{"owner_id":1,"id":2,"artist":"A","title":"B","content_restricted":1,
            "url":"https://cdn.example/a.m3u8"}""")
        assertNull(VkMusicClient.parseStream(item))
        assertFalse(requireNotNull(VkMusicClient.parseTrack(item)).available)
        item.remove("content_restricted")
        item.put("url", "https://vk.com/mp3/audio_api_unavailable.mp3")
        assertNull(VkMusicClient.parseStream(item))
        assertFalse(requireNotNull(VkMusicClient.parseTrack(item)).available)
        item.remove("url")
        assertTrue(requireNotNull(VkMusicClient.parseTrack(item)).available)
        assertNull(VkMusicClient.parseStream(item))
    }

    @Test fun vkParsesOnlyValidItemsInResponse() {
        val root = JSONObject("""{"response":{"items":[{},{"id":2,"owner_id":1,"title":"Song"}]}}""")
        assertEquals(listOf("1_2"), VkMusicClient.parseTracks(root).map { it.id })
        assertTrue(VkMusicClient.parseTracks(JSONObject("""{"error":{"error_code":201}}""")).isEmpty())
    }
}
