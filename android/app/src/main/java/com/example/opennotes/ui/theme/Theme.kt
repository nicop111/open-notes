package com.example.opennotes.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import com.example.opennotes.data.settings.ThemeMode

// The colors come from the shared palette of all Open Notes apps (design/palette.json), generated
// into `Palette.kt` at build time. Dynamic color (from the wallpaper) is an opt-in setting.

@Composable
fun OpenNotesTheme(
    themeMode: ThemeMode = ThemeMode.System,
    dynamicColor: Boolean = false,
    content: @Composable () -> Unit,
) {
    val dark = when (themeMode) {
        ThemeMode.System -> isSystemInDarkTheme()
        ThemeMode.Light -> false
        ThemeMode.Dark -> true
    }
    val context = LocalContext.current
    // minSdk is 35, so dynamic color is always available.
    val colors: ColorScheme = when {
        dynamicColor && dark -> dynamicDarkColorScheme(context)
        dynamicColor -> dynamicLightColorScheme(context)
        dark -> PaletteDark
        else -> PaletteLight
    }
    MaterialTheme(colorScheme = colors, typography = AppTypography, content = content)
}
