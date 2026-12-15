package com.musiccli.android

import com.musiccli.android.ytm.YtmFailure
import com.musiccli.android.ytm.YtmParser
import com.musiccli.android.ytm.YtmSession
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class YtmPlayabilityTest {
    private fun response(status: String, reason: String = "") = JSONObject().put("playabilityStatus",
        JSONObject().put("status", status).put("reason", reason))

    @Test fun loginIsDistinctFromAgeCheck() {
        assertEquals(YtmFailure.AUTH_REQUIRED, YtmParser.playabilityError(response("LOGIN_REQUIRED", "Sign in")))
        assertEquals(YtmFailure.AGE_RESTRICTED, YtmParser.playabilityError(response("AGE_CHECK_REQUIRED")))
        assertEquals(YtmFailure.AGE_RESTRICTED,
            YtmParser.playabilityError(response("LOGIN_REQUIRED", "Sign in to confirm your age")))
        assertEquals(YtmFailure.AGE_RESTRICTED, YtmParser.playabilityError(response("CONTENT_CHECK_REQUIRED")))
    }

    @Test fun unavailableIsDistinctFromNetwork() {
        for (status in listOf("UNPLAYABLE", "GEO_RESTRICTED", "ERROR", "LIVE_STREAM_OFFLINE", "OK")) {
            assertEquals(status, YtmFailure.UNAVAILABLE, YtmParser.playabilityError(response(status)))
        }
        assertEquals(YtmFailure.NETWORK_ERROR, YtmParser.playabilityError(response("NETWORK_ERROR")))
        assertEquals(YtmFailure.NETWORK_ERROR, YtmParser.playabilityError(JSONObject()))
    }

    @Test fun parsesPlaylistContinuation() {
        val root = JSONObject("""{"contents":[{"continuationItemRenderer":{"continuationEndpoint":{"continuationCommand":{"token":"next"}}}}]}""")
        assertEquals("next", YtmParser.continuation(root))
        assertNull(YtmParser.continuation(JSONObject()))
    }

    @Test fun acceptsOnlyHeaderSafeGuestVisitorData() {
        val root = JSONObject().put("responseContext", JSONObject().put("visitorData", "guest_12%3D"))
        assertEquals("guest_12%3D", YtmParser.visitorData(root))
        root.getJSONObject("responseContext").put("visitorData", "bad\r\nheader")
        assertNull(YtmParser.visitorData(root))
        assertNull(YtmParser.visitorData(JSONObject()))
    }

    @Test fun cookieHeadersKeepOnlyYouTubeSessionFields() {
        val parsed = requireNotNull(YtmSession.parse("SID=abc; unknown=ignore; SAPISID=example"))
        assertEquals("SID=abc; SAPISID=example", parsed.cookieHeader())
        val headers = parsed.headers("https://music.youtube.com", 35)
        assertTrue(headers.getValue("Authorization").matches(Regex("SAPISIDHASH 35_[a-f0-9]{40}")))
        assertNull(YtmSession.parse("unknown=ignore"))
        assertNull(YtmSession.parse("SAPISID=bad\r\nInjected: test"))
    }
}
