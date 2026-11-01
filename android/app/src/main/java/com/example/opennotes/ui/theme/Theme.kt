package com.example.opennotes.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalContext
import com.example.opennotes.data.settings.ThemeMode

// The colors come from the color themes of all Open Notes apps (design/palette.json), generated
// into `Palette.kt` at build time. Dynamic color (from the wallpaper) is an opt-in setting.

/** The theme with this id; unknown ids (and "") get the default theme. */
fun colorTheme(id: String): ColorTheme =
    ColorThemes.firstOrNull { it.id == id } ?: ColorThemes.first { it.id == DEFAULT_COLOR_THEME }

@Composable
fun OpenNotesTheme(
    themeMode: ThemeMode = ThemeMode.System,
    colorTheme: String = DEFAULT_COLOR_THEME,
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
        dark -> colorTheme(colorTheme).dark
        else -> colorTheme(colorTheme).light
    }
    MaterialTheme(colorScheme = colors, typography = AppTypography, content = content)
}
