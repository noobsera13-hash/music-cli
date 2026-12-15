package com.musiccli.android.ui

import android.graphics.Bitmap
import android.graphics.drawable.BitmapDrawable
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import coil.compose.AsyncImage
import coil.imageLoader
import coil.request.ImageRequest
import com.musiccli.android.CoverMode
import com.musiccli.android.playback.AudioSpectrum
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

@Composable
internal fun CoverVisual(mode: CoverMode, artwork: Any?, playing: Boolean, modifier: Modifier) {
    val context = LocalContext.current
    val background = TerminalBackground
    val accent = TerminalGreen
    val secondary = TerminalCyan
    val ink = TerminalText
    val reactive = mode in setOf(CoverMode.Bars, CoverMode.Spikes, CoverMode.Plasma) && playing
    DisposableEffect(reactive) {
        AudioSpectrum.visible = reactive
        onDispose { AudioSpectrum.visible = false; AudioSpectrum.reset() }
    }
    val levels by AudioSpectrum.bands.collectAsStateWithLifecycle()
    val phase = if (playing && mode in listOf(CoverMode.Cassette, CoverMode.Plasma)) {
        rememberInfiniteTransition(label = "player visual").animateFloat(0f, 360f,
            infiniteRepeatable(tween(4200, easing = LinearEasing)), label = "rotation").value
    } else 0f

    Box(modifier.background(background), contentAlignment = Alignment.Center) {
        when (mode) {
            CoverMode.Hd -> {
                Text("♫", color = TerminalMuted, style = MaterialTheme.typography.headlineSmall)
                AsyncImage(artwork, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            }
            CoverMode.Pixel, CoverMode.Ascii -> {
                val bitmap by produceState<Bitmap?>(null, artwork, mode) {
                    value = null
                    if (artwork != null) {
                        val bitmapResult = context.imageLoader.execute(ImageRequest.Builder(context).data(artwork)
                            .allowHardware(false).size(80).build()).drawable as? BitmapDrawable
                        value = bitmapResult?.bitmap?.let { Bitmap.createScaledBitmap(it, 28, if (mode == CoverMode.Ascii) 17 else 28, true) }
                    }
                }
                val image = bitmap
                if (image == null) {
                    Text("♫", color = TerminalMuted, style = MaterialTheme.typography.headlineSmall)
                } else if (mode == CoverMode.Pixel) {
                    Image(image.asImageBitmap(), "Пиксельная обложка", Modifier.fillMaxSize(),
                        contentScale = ContentScale.FillBounds, filterQuality = FilterQuality.None)
                } else {
                    val glyphs = " .:-=+*#%@"
                    val ascii = (0 until image.height).joinToString("\n") { y ->
                        (0 until image.width).map { x ->
                            val pixel = image.getPixel(x, y)
                            val grey = (0.2126 * android.graphics.Color.red(pixel) +
                                0.7152 * android.graphics.Color.green(pixel) + 0.0722 * android.graphics.Color.blue(pixel))
                            glyphs[(grey / 255 * glyphs.lastIndex).toInt().coerceIn(0, glyphs.lastIndex)]
                        }.joinToString("")
                    }
                    Text(ascii, color = accent, fontFamily = FontFamily.Monospace, fontSize = 10.sp, lineHeight = 11.sp,
                        softWrap = false, modifier = Modifier.padding(4.dp))
                }
            }
            CoverMode.Cassette -> {
                Canvas(Modifier.fillMaxSize()) {
                    val body = Size(size.width * .94f, size.height * .58f)
                    val origin = Offset(size.width * .03f, size.height * .21f)
                    drawRoundRect(Brush.verticalGradient(listOf(Color(0xff46515d), Color(0xff1a232e))),
                        origin, body, CornerRadius(14.dp.toPx()))
                    val rail = Offset(size.width * .18f, size.height * .41f)
                    drawRoundRect(Color(0xff101318), rail, Size(size.width * .64f, size.height * .18f), CornerRadius(5.dp.toPx()))
                    val radius = size.width * .092f
                    for (x in listOf(.28f, .72f)) {
                        val hub = Offset(size.width * x, size.height * .5f)
                        drawCircle(ink.copy(alpha = .8f), radius, hub, style = Stroke(2.dp.toPx()))
                        rotate(phase * (if (x < .5f) 1 else -1), hub) {
                            repeat(6) { index ->
                                val angle = index * PI / 3
                                val delta = Offset(cos(angle).toFloat(), sin(angle).toFloat()) * radius
                                drawLine(accent, hub + delta * .46f, hub + delta * .84f, strokeWidth = 2.dp.toPx())
                            }
                        }
                    }
                    drawLine(secondary.copy(alpha = .6f), Offset(size.width * .18f, size.height * .66f),
                        Offset(size.width * .82f, size.height * .66f), strokeWidth = 2.dp.toPx())
                }
                AsyncImage(artwork, "Обложка кассеты", Modifier.size(44.dp).clip(CircleShape), contentScale = ContentScale.Crop)
            }
            CoverMode.Bars -> Canvas(Modifier.fillMaxSize().padding(12.dp)) {
                val width = size.width / levels.size
                levels.forEachIndexed { index, level ->
                    val bar = size.height * (.04f + .91f * level)
                    drawRect(Brush.verticalGradient(listOf(accent, secondary), size.height - bar, size.height),
                        Offset(index * width, size.height - bar), Size(width * .70f, bar))
                }
            }
            CoverMode.Spikes, CoverMode.Plasma -> Canvas(Modifier.fillMaxSize()) {
                val radius = size.minDimension * .22f
                if (mode == CoverMode.Plasma) {
                    val colors = listOf(secondary, accent, Color(0xffc968e8))
                    colors.forEachIndexed { layer, color ->
                        val wave = Path()
                        repeat(96) { index ->
                            val angle = 2 * PI * index / 96
                            val level = levels[(index / 4 + layer * 4) % levels.size]
                            val ripple = sin(angle * (4 + layer) + phase * PI / 180).toFloat()
                            val distance = radius * (.86f + layer * .26f + ripple * (.13f + level * .59f))
                            val point = center + Offset(cos(angle).toFloat(), sin(angle).toFloat()) * distance
                            if (index == 0) wave.moveTo(point.x, point.y) else wave.lineTo(point.x, point.y)
                        }
                        wave.close()
                        drawPath(wave, color.copy(alpha = .60f), style = Stroke((2 + layer).dp.toPx()))
                    }
                } else {
                    drawCircle(accent.copy(alpha = .25f), radius, style = Stroke(1.dp.toPx()))
                    levels.forEachIndexed { index, level ->
                        val angle = index * 2 * PI / levels.size
                        val direction = Offset(cos(angle).toFloat(), sin(angle).toFloat())
                        drawLine(if (index % 2 == 0) accent else secondary, center + direction * radius,
                            center + direction * (radius * (1.13f + level)), 2.dp.toPx())
                    }
                }
            }
        }
    }
}
