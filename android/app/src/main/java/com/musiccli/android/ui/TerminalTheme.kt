package com.musiccli.android.ui

import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily

private data class Palette(
    val background: Color, val surface: Color, val accent: Color, val secondary: Color,
    val amber: Color, val text: Color, val muted: Color, val border: Color,
)

private val terminal = Palette(Color(0xFF0B0F14), Color(0xFF121821), Color(0xFF58F5A6), Color(0xFF5CE1E6),
    Color(0xFFFFB86C), Color(0xFFE6EDF3), Color(0xFFA0AAB6), Color(0xFF354155))
private val retro = Palette(Color(0xFF1E1416), Color(0xFF302022), Color(0xFFFFC979), Color(0xFFFFA68E),
    Color(0xFFFFAF87), Color(0xFFFFF1DF), Color(0xFFC9ACA0), Color(0xFF74514F))
private val localPalette = staticCompositionLocalOf { terminal }

internal val TerminalBackground: Color @Composable get() = localPalette.current.background
internal val TerminalSurface: Color @Composable get() = localPalette.current.surface
internal val TerminalGreen: Color @Composable get() = localPalette.current.accent
internal val TerminalCyan: Color @Composable get() = localPalette.current.secondary
internal val TerminalAmber: Color @Composable get() = localPalette.current.amber
internal val TerminalText: Color @Composable get() = localPalette.current.text
internal val TerminalMuted: Color @Composable get() = localPalette.current.muted
internal val TerminalBorder: Color @Composable get() = localPalette.current.border

private fun Palette.scheme() = darkColorScheme(
    primary = accent, onPrimary = background, primaryContainer = surface, onPrimaryContainer = accent,
    secondary = secondary, onSecondary = background, tertiary = amber,
    background = background, onBackground = text, surface = surface, onSurface = text, surfaceVariant = surface,
    onSurfaceVariant = muted, error = amber, onError = background, outline = muted, outlineVariant = border,
)

private val terminalColors = terminal.scheme()
private val retroColors = retro.scheme()

private val defaultType = Typography()
private val mono = FontFamily.Monospace
private val terminalType = with(defaultType) {
    copy(
        displayLarge = displayLarge.copy(fontFamily = mono),
        displayMedium = displayMedium.copy(fontFamily = mono),
        displaySmall = displaySmall.copy(fontFamily = mono),
        headlineLarge = headlineLarge.copy(fontFamily = mono),
        headlineMedium = headlineMedium.copy(fontFamily = mono),
        headlineSmall = headlineSmall.copy(fontFamily = mono),
        titleLarge = titleLarge.copy(fontFamily = mono),
        titleMedium = titleMedium.copy(fontFamily = mono),
        titleSmall = titleSmall.copy(fontFamily = mono),
        bodyLarge = bodyLarge.copy(fontFamily = mono),
        bodyMedium = bodyMedium.copy(fontFamily = mono),
        bodySmall = bodySmall.copy(fontFamily = mono),
        labelLarge = labelLarge.copy(fontFamily = mono),
        labelMedium = labelMedium.copy(fontFamily = mono),
        labelSmall = labelSmall.copy(fontFamily = mono),
    )
}

@Composable
internal fun TerminalTheme(useRetro: Boolean = false, content: @Composable () -> Unit) {
    val palette = if (useRetro) retro else terminal
    CompositionLocalProvider(localPalette provides palette, LocalContentColor provides palette.text) {
        MaterialTheme(colorScheme = if (useRetro) retroColors else terminalColors, typography = terminalType, content = content)
    }
}
