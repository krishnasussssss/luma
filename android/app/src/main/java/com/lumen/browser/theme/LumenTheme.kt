package com.lumen.browser.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import com.lumen.browser.data.ThemePreference

@Immutable
data class LumenPalette(
    val bgWindow: Color,
    val bgChrome: Color,
    val surface: Color,
    val surfaceSubtle: Color,
    val text: Color,
    val muted: Color,
    val accent: Color,
    val separator: Color,
    val glassOverlay: Color,
    val isDark: Boolean,
    val isPrivate: Boolean,
)

val LightLumenPalette = LumenPalette(
    bgWindow = Color(0xFFF5F5F7),
    bgChrome = Color(0xFFF5F5F7),
    surface = Color(0xFFFFFFFF),
    surfaceSubtle = Color(0x0D000000),
    text = Color(0xFF1D1D1F),
    muted = Color(0xFF6E6E73),
    accent = Color(0xFF007AFF),
    separator = Color(0x17000000),
    glassOverlay = Color(0xCCF2F4F8),
    isDark = false,
    isPrivate = false,
)

val DarkLumenPalette = LumenPalette(
    bgWindow = Color(0xFF1E1E1E),
    bgChrome = Color(0xFF1E1E1E),
    surface = Color(0xFF2C2C2E),
    surfaceSubtle = Color(0x14FFFFFF),
    text = Color(0xFFF5F5F7),
    muted = Color(0xFF98989D),
    accent = Color(0xFF0A84FF),
    separator = Color(0x1AFFFFFF),
    glassOverlay = Color(0xCC14161C),
    isDark = true,
    isPrivate = false,
)

val PrivateLumenPalette = LumenPalette(
    bgWindow = Color(0xFF1A1D46),
    bgChrome = Color(0xFF1A1D46),
    surface = Color(0xFF3B3B5E),
    surfaceSubtle = Color(0x28D5B0B0),
    text = Color(0xFFF4F0EB),
    muted = Color(0xFFD5B0B0),
    accent = Color(0xFFD5B0B0),
    separator = Color(0x38D5B0B0),
    glassOverlay = Color(0xD6121430),
    isDark = true,
    isPrivate = true,
)

val LocalLumenColors = staticCompositionLocalOf { DarkLumenPalette }

@Composable
fun LumenTheme(
    preference: ThemePreference,
    isPrivate: Boolean,
    content: @Composable () -> Unit,
) {
    val systemDark = isSystemInDarkTheme()
    val palette = when {
        isPrivate -> PrivateLumenPalette
        preference == ThemePreference.LIGHT -> LightLumenPalette
        preference == ThemePreference.DARK -> DarkLumenPalette
        systemDark -> DarkLumenPalette
        else -> LightLumenPalette
    }

    val colorScheme = if (palette.isDark) {
        darkColorScheme(
            primary = palette.accent,
            background = palette.bgWindow,
            surface = palette.surface,
            onPrimary = if (palette.isPrivate) Color(0xFF1A1D46) else Color.White,
            onBackground = palette.text,
            onSurface = palette.text,
            surfaceVariant = palette.surfaceSubtle,
            onSurfaceVariant = palette.muted,
            outline = palette.separator,
        )
    } else {
        lightColorScheme(
            primary = palette.accent,
            background = palette.bgWindow,
            surface = palette.surface,
            onPrimary = Color.White,
            onBackground = palette.text,
            onSurface = palette.text,
            surfaceVariant = palette.surfaceSubtle,
            onSurfaceVariant = palette.muted,
            outline = palette.separator,
        )
    }

    CompositionLocalProvider(LocalLumenColors provides palette) {
        MaterialTheme(
            colorScheme = colorScheme,
            content = content,
        )
    }
}
