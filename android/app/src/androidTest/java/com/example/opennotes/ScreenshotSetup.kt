package com.example.opennotes

import android.net.Uri
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.example.opennotes.data.settings.NotesLayout
import com.example.opennotes.data.settings.ThemeMode
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Prepares the app for the README screenshots (`scripts/android-screenshots.sh`), not a real
 * test: skipped unless the runner gets `-e screenshots true`. Arguments:
 * `backup` – a backup file to import (readable by the app), `theme` – System/Light/Dark,
 * `color` – a palette theme id, `layout` – List/Gallery, `clips` – texts to pin to the clipboard,
 * separated by `|`.
 */
@RunWith(AndroidJUnit4::class)
class ScreenshotSetup {
    @Test
    fun setUp(): Unit = runBlocking {
        val args = InstrumentationRegistry.getArguments()
        assumeTrue(args.getString("screenshots") == "true")
        val app = InstrumentationRegistry.getInstrumentation().targetContext.applicationContext as OpenNotesApp
        app.startState.first { it is StartState.Ready }
        args.getString("backup")?.let { path ->
            val result = app.container.backup.import(Uri.fromFile(File(path)))
            println("imported: $result")
        }
        args.getString("clips")?.split("|")?.forEach { app.container.clipboard.add(it) }
        app.settings.setDynamicColor(false)
        args.getString("theme")?.let { app.settings.setThemeMode(ThemeMode.valueOf(it)) }
        args.getString("color")?.let { app.settings.setColorTheme(it) }
        args.getString("layout")?.let { app.settings.setLayout(NotesLayout.valueOf(it)) }
        Unit
    }
}
