package com.musiccli.android.sources

import android.content.Context
import android.net.Uri
import com.musiccli.android.playback.QueueTrack
import org.json.JSONArray
import org.json.JSONObject

internal data class RadioStation(val name: String, val url: String) {
    fun toQueueTrack() = QueueTrack(Uri.parse(url), name, "", null, null, null, "Радио", null)
}

internal class RadioRepository(context: Context) {
    private val preferences = context.getSharedPreferences("radio_presets", Context.MODE_PRIVATE)

    fun stations(): List<RadioStation> = PRESETS + custom()

    fun add(name: String, address: String) {
        val url = httpsUrl(address.trim()) ?: throw SourceException("Введи HTTPS-ссылку на аудиопоток.")
        require(name.isNotBlank()) { "Введи название станции." }
        if (stations().any { it.url == url }) throw SourceException("Такая станция уже есть.")
        val stations = custom() + RadioStation(name.trim(), url)
        preferences.edit().putString("custom", JSONArray(stations.map {
            JSONObject().put("name", it.name).put("url", it.url)
        }).toString()).apply()
    }

    private fun custom() = JSONArray(preferences.getString("custom", "[]")).objects().mapNotNull {
        val url = httpsUrl(it.value("url")) ?: return@mapNotNull null
        RadioStation(it.value("name") ?: return@mapNotNull null, url)
    }

    private companion object {
        val PRESETS = listOf(
            RadioStation("SomaFM · Groove Salad", "https://ice2.somafm.com/groovesalad-128-mp3"),
            RadioStation("SomaFM · Drone Zone", "https://ice2.somafm.com/dronezone-128-mp3"),
            RadioStation("Radio Paradise · Main Mix", "https://stream.radioparadise.com/mp3-192"),
            RadioStation("KEXP", "https://kexp-mp3-128.streamguys1.com/kexp128.mp3"),
        )
    }
}
