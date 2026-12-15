package com.musiccli.android.accounts

import android.os.SystemClock
import com.musiccli.android.sources.SourceException
import com.musiccli.android.sources.SourceHttp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.FormBody
import okhttp3.Request
import org.json.JSONObject

internal class YandexDeviceLogin(private val clientId: String, private val clientSecret: String) {
    suspend fun authorize(showCode: (String) -> Unit): String {
        val code = post("device/code", mapOf("client_id" to clientId))
        val deviceCode = code.optString("device_code").takeIf(String::isNotBlank)
            ?: throw SourceException("Яндекс OAuth не выдал код. Проверь Client ID.")
        val userCode = code.optString("user_code").takeIf(String::isNotBlank)
            ?: throw SourceException("Яндекс OAuth не выдал код подтверждения.")
        val expiry = SystemClock.elapsedRealtime() + code.optLong("expires_in", 300).coerceIn(1, 600) * 1000
        var interval = code.optLong("interval", 5).coerceIn(1, 60) * 1000
        showCode(userCode)
        while (SystemClock.elapsedRealtime() < expiry) {
            delay(interval)
            val result = post("token", mapOf(
                "grant_type" to "device_code", "code" to deviceCode,
                "client_id" to clientId, "client_secret" to clientSecret,
            ))
            result.optString("access_token").takeIf(String::isNotBlank)?.let { return it }
            when (result.optString("error")) {
                "authorization_pending" -> Unit
                "slow_down" -> interval += 5000
                "access_denied" -> throw SourceException("Вход в Яндекс отменён.")
                "expired_token", "invalid_grant" -> break
                else -> throw SourceException("Яндекс отклонил код. Проверь параметры OAuth-приложения.")
            }
        }
        throw SourceException("Код Яндекса истёк. Запроси новый.")
    }

    private suspend fun post(path: String, fields: Map<String, String>): JSONObject = withContext(Dispatchers.IO) {
        val body = FormBody.Builder().apply { fields.forEach { (key, value) -> add(key, value) } }.build()
        val request = Request.Builder().url("https://oauth.yandex.ru/$path").post(body).build()
        SourceHttp.client.newCall(request).execute().use { response ->
            val source = response.body?.source() ?: throw SourceException("Яндекс OAuth прислал пустой ответ.")
            if (source.request(65_537)) throw SourceException("Ответ Яндекс OAuth слишком большой.")
            JSONObject(source.readUtf8())
        }
    }

    companion object { const val VERIFY_URL = "https://oauth.yandex.ru/device" }
}
