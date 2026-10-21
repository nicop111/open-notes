package com.example.opennotes

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.widget.Toast
import com.example.opennotes.data.sync.SyncWorker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Share target "Open Notes clipboard": pins the shared text to the clipboard pinboard right away
 * (no screen, no questions) and lets sync send it to the other devices.
 */
class ClipShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val text = intent.takeIf { it.action == Intent.ACTION_SEND }?.let {
            it.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() ?: it.getStringExtra(Intent.EXTRA_SUBJECT)
        }
        finish()
        if (text.isNullOrBlank()) return
        val app = application as OpenNotesApp
        app.appScope.launch {
            val state = app.startState.first { it !is StartState.Loading }
            val message = when {
                state !is StartState.Ready -> "Open Open Notes once to unlock it, then share again"
                app.container.clipboard.add(text) -> {
                    // Pushes even if the process ends before the regular sync request runs.
                    SyncWorker.runOnce(app)
                    "Added to the clipboard"
                }
                else -> "This text is too long for the clipboard"
            }
            withContext(Dispatchers.Main) { Toast.makeText(app, message, Toast.LENGTH_SHORT).show() }
        }
    }
}
