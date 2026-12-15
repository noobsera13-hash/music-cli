package com.musiccli.android.ui

import android.annotation.SuppressLint
import android.net.Uri
import android.view.View
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.musiccli.android.AccountsState
import com.musiccli.android.CoverMode
import com.musiccli.android.MobileFeatures
import com.musiccli.android.PlayerPreferences
import com.musiccli.android.accounts.AccountProvider
import com.musiccli.android.accounts.YandexDeviceLogin
import com.musiccli.android.ytm.YtmClient
import com.musiccli.android.ytm.YtmSession

@Composable
internal fun SettingsScreen(
    state: AccountsState,
    preferences: PlayerPreferences,
    mobile: MobileFeatures,
    openAccount: (AccountProvider) -> Unit,
    retryYouTube: (() -> Unit)?,
) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("Аккаунты", style = MaterialTheme.typography.titleLarge)
        state.error?.let { StatusPanel(it, TerminalAmber) }
        for (provider in AccountProvider.entries) {
            val connected = provider in state.signedIn
            val note = if (connected) "Аккаунт подключён" else if (provider == AccountProvider.YouTube) "Гостевой режим" else "Аккаунт не подключён"
            StatusPanel("${provider.label} · $note") {
                TerminalButton(if (connected) "Сменить" else "Войти", { openAccount(provider) }, enabled = state.busy == null)
                if (provider == AccountProvider.YouTube && retryYouTube != null) {
                    TerminalButton("Повторить", retryYouTube, enabled = state.busy == null)
                }
                if (connected) TerminalButton("Выйти", { mobile.logout(provider) }, enabled = state.busy == null)
            }
        }
        Text("Оформление", style = MaterialTheme.typography.titleLarge)
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TerminalButton("Terminal", { mobile.setRetro(false) }, color = if (!preferences.retro) TerminalGreen else TerminalMuted)
            TerminalButton("Retro", { mobile.setRetro(true) }, color = if (preferences.retro) TerminalGreen else TerminalMuted)
        }
        CoverModeChooser(preferences.coverMode, mobile::setCoverMode)
    }
}

@Composable
internal fun CoverModeChooser(selected: CoverMode, onSelect: (CoverMode) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text("Вид обложки", color = TerminalCyan, style = MaterialTheme.typography.titleSmall)
        CoverMode.entries.chunked(3).forEach { group ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                group.forEach { mode ->
                    TerminalButton(mode.label, { onSelect(mode) }, Modifier.weight(1f),
                        color = if (mode == selected) TerminalGreen else TerminalMuted)
                }
            }
        }
    }
}

@Composable
internal fun AccountDialog(
    provider: AccountProvider, state: AccountsState, mobile: MobileFeatures,
    afterConnect: () -> Unit, dismiss: () -> Unit,
) {
    var credential by remember(provider) { mutableStateOf("") }
    var web by remember(provider) { mutableStateOf(false) }
    var device by remember(provider) { mutableStateOf(false) }
    var id by remember(provider) { mutableStateOf("") }
    var secret by remember(provider) { mutableStateOf("") }
    val browser = LocalUriHandler.current
    val isYouTube = provider == AccountProvider.YouTube
    val progress = state.busy == provider
    if (web) {
        YouTubeLoginWeb(onCookie = { cookies ->
            credential = cookies
            web = false
            mobile.signIn(provider, cookies, afterConnect)
        }, dismiss = { web = false })
        return
    }

    AlertDialog(
        onDismissRequest = {
            if (state.deviceCode != null) mobile.cancelAccount()
            dismiss()
        },
        title = { Text("Вход · ${provider.label}") },
        text = {
            Column(Modifier.heightIn(max = 430.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val code = state.deviceCode
                if (device && code != null) {
                    Text("Введи этот код на странице Яндекс ID.")
                    SelectionContainer { Text(code, color = TerminalGreen, style = MaterialTheme.typography.headlineSmall) }
                    TerminalButton("Открыть Яндекс ID", { browser.openUri(YandexDeviceLogin.VERIFY_URL) })
                } else if (device) {
                    Text("Нужны Client ID и секрет твоего приложения Яндекс OAuth с доступом к Музыке.")
                    OutlinedTextField(id, { id = it }, label = { Text("Client ID") }, singleLine = true)
                    OutlinedTextField(secret, { secret = it }, label = { Text("Секрет клиента") },
                        visualTransformation = PasswordVisualTransformation(), singleLine = true)
                    TerminalButton("Вставить токен", { device = false }, enabled = !progress)
                } else {
                    if (isYouTube) {
                        TerminalButton("Открыть вход Google", { web = true }, enabled = !progress)
                        Text("Можно вставить заголовок Cookie своей сессии music.youtube.com.")
                    } else {
                        Text(if (provider == AccountProvider.Vk) "Вставь токен VK с разрешением на аудио."
                            else "Вставь токен Яндекс OAuth с доступом к Музыке.")
                    }
                    OutlinedTextField(credential, { credential = it.take(24_000) },
                        label = { Text(if (isYouTube) "Cookie" else "Токен") }, singleLine = true,
                        visualTransformation = PasswordVisualTransformation(), enabled = !progress)
                    if (provider == AccountProvider.Yandex) {
                        TerminalButton("Войти по коду устройства", { device = true }, enabled = !progress)
                    }
                }
                if (progress) LoadingIndicator(if (code == null) "Подключаю аккаунт…" else "Жду подтверждения…")
                state.error?.let { Text(it, color = TerminalAmber) }
            }
        },
        confirmButton = {
            if (device) {
                TerminalButton("Получить код", { mobile.yandexDeviceLogin(id, secret, afterConnect) },
                    enabled = !progress && id.isNotBlank() && secret.isNotBlank())
            } else {
                TerminalButton("Подключить", { mobile.signIn(provider, credential, afterConnect) },
                    enabled = !progress && credential.isNotBlank())
            }
        },
        dismissButton = {
            TerminalButton(if (isYouTube && provider !in state.signedIn) "Гостевой режим" else "Закрыть", {
                if (state.deviceCode != null) mobile.cancelAccount()
                dismiss()
            })
        },
    )
}

@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun YouTubeLoginWeb(onCookie: (String) -> Unit, dismiss: () -> Unit) {
    val context = LocalContext.current
    val cookies = remember { CookieManager.getInstance() }
    var reported by remember { mutableStateOf(false) }
    val view = remember {
        WebView(context).apply {
            importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = true
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            settings.mixedContentMode = android.webkit.WebSettings.MIXED_CONTENT_NEVER_ALLOW
            cookies.setAcceptThirdPartyCookies(this, false)
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean =
                    request.isForMainFrame && !allowed(request.url)

                override fun onPageFinished(view: WebView, url: String) {
                    if (Uri.parse(url).host !in setOf("music.youtube.com", "www.youtube.com")) return
                    val header = cookies.getCookie(YtmClient.MUSIC_ORIGIN) ?: return
                    if (!reported && YtmSession.parse(header) != null) {
                        reported = true
                        onCookie(header)
                    }
                }
            }
        }
    }
    DisposableEffect(view) {
        var active = true
        cookies.removeAllCookies {
            if (active) view.loadUrl("https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F")
        }
        onDispose {
            active = false
            view.stopLoading()
            view.clearHistory()
            view.clearCache(true)
            view.destroy()
            android.webkit.WebStorage.getInstance().deleteAllData()
            cookies.removeAllCookies { cookies.flush() }
        }
    }

    Dialog(onDismissRequest = dismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        BackHandler { if (view.canGoBack()) view.goBack() else dismiss() }
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().padding(8.dp)) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TerminalButton("Закрыть", dismiss)
                    Text("Вход Google", modifier = Modifier.padding(vertical = 12.dp), color = TerminalCyan)
                }
                AndroidView(factory = { view }, modifier = Modifier.weight(1f).fillMaxWidth())
                Text("Если Google отклонит встроенный вход, закрой окно и вставь Cookie своей сессии.",
                    modifier = Modifier.padding(8.dp), color = TerminalMuted, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

private fun allowed(uri: Uri): Boolean =
    uri.scheme == "https" && uri.host in setOf("accounts.google.com", "music.youtube.com", "www.youtube.com", "consent.youtube.com", "consent.google.com")
