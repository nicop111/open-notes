package com.example.opennotes

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.ui.AppNavigation
import com.example.opennotes.ui.theme.OpenNotesTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val container = (application as OpenNotesApp).container
        setContent {
            val settings by container.settings.settings.collectAsStateWithLifecycle(Settings())
            OpenNotesTheme(themeMode = settings.themeMode, dynamicColor = settings.dynamicColor) {
                AppNavigation()
            }
        }
    }
}
