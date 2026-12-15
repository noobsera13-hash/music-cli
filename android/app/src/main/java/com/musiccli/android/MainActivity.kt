package com.musiccli.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.musiccli.android.ui.MusicCliApp
import com.musiccli.android.ui.TerminalTheme

class MainActivity : ComponentActivity() {
    private val model by viewModels<MainViewModel>()
    private val audioPermission: String
        get() = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Manifest.permission.READ_MEDIA_AUDIO
        } else {
            Manifest.permission.READ_EXTERNAL_STORAGE
        }
    private var showNotificationRequest by mutableStateOf(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.TRANSPARENT),
        )
        if (savedInstanceState == null) openPlayerIfRequested(intent)
        refreshPermissions()

        setContent {
            val tab by model.tab.collectAsStateWithLifecycle()
            val library by model.localState.collectAsStateWithLifecycle()
            val ytm by model.ytmState.collectAsStateWithLifecycle()
            val playback by model.player.state.collectAsStateWithLifecycle()
            val preferences by model.mobile.preferences.collectAsStateWithLifecycle()
            var audioRequested by rememberSaveable { mutableStateOf(false) }
            var notificationsDismissed by rememberSaveable { mutableStateOf(false) }
            val audioLauncher = rememberLauncherForActivityResult(
                ActivityResultContracts.RequestPermission(),
            ) { model.setAudioPermission(it) }
            val notificationLauncher = rememberLauncherForActivityResult(
                ActivityResultContracts.RequestPermission(),
            ) { notificationsDismissed = true }

            BackHandler(enabled = tab != UiTab.Local) { model.selectTab(UiTab.Local) }
            TerminalTheme(preferences.retro) {
                MusicCliApp(
                    model = model,
                    tab = tab,
                    library = library,
                    ytm = ytm,
                    playback = playback,
                    grantAudio = {
                        if (audioRequested && !shouldShowRequestPermissionRationale(audioPermission)) {
                            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
                        } else {
                            audioRequested = true
                            audioLauncher.launch(audioPermission)
                        }
                    },
                    askNotifications = showNotificationRequest && !notificationsDismissed,
                    grantNotifications = {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                            notificationLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
                        }
                    },
                    dismissNotifications = { notificationsDismissed = true },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        refreshPermissions()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        openPlayerIfRequested(intent)
    }

    private fun openPlayerIfRequested(intent: Intent) {
        if (intent.getBooleanExtra(OPEN_PLAYER, false)) model.selectTab(UiTab.Player)
    }

    private fun refreshPermissions() {
        model.setAudioPermission(checkSelfPermission(audioPermission) == PackageManager.PERMISSION_GRANTED)
        showNotificationRequest = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
    }

    internal companion object {
        const val OPEN_PLAYER = "com.musiccli.android.OPEN_PLAYER"
    }
}
