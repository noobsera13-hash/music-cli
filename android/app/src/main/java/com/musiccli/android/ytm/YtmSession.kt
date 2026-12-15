package com.musiccli.android.ytm

import java.security.MessageDigest

internal class YtmSession private constructor(private val cookies: Map<String, String>) {
    fun headers(origin: String, seconds: Long = System.currentTimeMillis() / 1000): Map<String, String> {
        val sid = cookies["SAPISID"] ?: cookies.getValue("__Secure-3PAPISID")
        val hash = MessageDigest.getInstance("SHA-1").digest("$seconds $sid $origin".toByteArray())
            .joinToString("") { "%02x".format(it) }
        return mapOf(
            "Cookie" to cookieHeader(),
            "Authorization" to "SAPISIDHASH ${seconds}_$hash",
            "X-Goog-AuthUser" to "0",
            "X-Origin" to origin,
        )
    }

    fun cookieHeader(): String = cookies.entries.joinToString("; ") { (key, value) -> "$key=$value" }

    companion object {
        private val names = setOf("SID", "HSID", "SSID", "APISID", "SAPISID", "SIDCC", "LOGIN_INFO",
            "__Secure-1PSID", "__Secure-3PSID", "__Secure-1PAPISID", "__Secure-3PAPISID",
            "__Secure-1PSIDTS", "__Secure-3PSIDTS", "__Secure-1PSIDCC", "__Secure-3PSIDCC", "__Secure-YEC", "VISITOR_INFO1_LIVE")

        fun parse(header: String): YtmSession? {
            val fields = header.removePrefix("Cookie:").split(';').mapNotNull { item ->
                val pair = item.trim().split('=', limit = 2)
                if (pair.size == 2 && pair[0] in names && pair[1].isNotEmpty() &&
                    pair[1].all { it.code in 0x21..0x7e && it !in ",\\\"" }) {
                    pair[0] to pair[1]
                } else null
            }.toMap()
            return if ("SAPISID" in fields || "__Secure-3PAPISID" in fields) YtmSession(fields) else null
        }
    }
}
