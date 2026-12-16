package tech.chaitalks.arthasastra.ui

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color

/** The website's X-style palette (static/app.css), light and dark. */
@Immutable
data class ArthaColors(
    val bg: Color,
    val text: Color,
    val muted: Color,
    val line: Color,
    /** Borders of inputs, switches and outlined buttons (the website's --field-line). */
    val fieldLine: Color,
    val field: Color,
    val track: Color,
    val accent: Color,
    val pos: Color,
    val neg: Color,
    val warn: Color,
)

private val Light = ArthaColors(
    bg = Color(0xFFFFFFFF), text = Color(0xFF0F1419), muted = Color(0xFF536471), line = Color(0xFFEFF3F4), fieldLine = Color(0xFFCFD9DE),
    field = Color(0xFFEFF3F4), track = Color(0xFFEFF3F4), accent = Color(0xFF1D9BF0), pos = Color(0xFF00BA7C),
    neg = Color(0xFFF4212E), warn = Color(0xFFB98A00),
)

private val Dark = ArthaColors(
    bg = Color(0xFF000000), text = Color(0xFFFFFFFF), muted = Color(0xFF999999), line = Color(0x26FFFFFF), fieldLine = Color(0x33FFFFFF),
    field = Color(0xFF202327), track = Color(0x26FFFFFF), accent = Color(0xFF1D9BF0), pos = Color(0xFF00BA7C),
    neg = Color(0xFFF4212E), warn = Color(0xFFFFD400),
)

val LocalArtha = staticCompositionLocalOf { Dark }

@Composable
fun ArthaTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val c = if (dark) Dark else Light
    val scheme = if (dark) {
        darkColorScheme(
            primary = c.accent, onPrimary = Color.White, background = c.bg, onBackground = c.text,
            surface = c.bg, onSurface = c.text, surfaceVariant = c.field, onSurfaceVariant = c.muted,
            surfaceContainer = c.bg, surfaceContainerHigh = Color(0xFF16181C), surfaceContainerHighest = c.field,
            outline = c.fieldLine, outlineVariant = c.line, error = c.neg, secondaryContainer = Color(0x331D9BF0),
            onSecondaryContainer = c.text,
        )
    } else {
        lightColorScheme(
            primary = c.accent, onPrimary = Color.White, background = c.bg, onBackground = c.text,
            surface = c.bg, onSurface = c.text, surfaceVariant = c.field, onSurfaceVariant = c.muted,
            surfaceContainer = c.bg, surfaceContainerHigh = Color(0xFFF7F9F9), surfaceContainerHighest = c.field,
            outline = c.fieldLine, outlineVariant = c.line, error = c.neg, secondaryContainer = Color(0x221D9BF0),
            onSecondaryContainer = c.text,
        )
    }
    CompositionLocalProvider(LocalArtha provides c) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}
