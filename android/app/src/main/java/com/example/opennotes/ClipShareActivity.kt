package com.example.opennotes

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import com.example.opennotes.data.sync.SyncWorker
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Share target "Clipboard": pins the shared text or files (decision 0018) to the clipboard
 * pinboard right away (no screen, no questions) and lets sync send them to the other devices.
 * The (invisible) activity stays until shared files are read: the permission to read them ends
 * with it.
 */
class ClipShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val streams: List<Uri> = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java))
            Intent.ACTION_SEND_MULTIPLE -> intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
            else -> emptyList()
        }
        val text = intent.takeIf { it.action == Intent.ACTION_SEND && streams.isEmpty() }?.let {
            it.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString() ?: it.getStringExtra(Intent.EXTRA_SUBJECT)
        }
        if (text.isNullOrBlank() && streams.isEmpty()) return finish()
        val app = application as OpenNotesApp
        app.appScope.launch {
            val state = app.startState.first { it !is StartState.Loading }
            val message = when {
                state !is StartState.Ready -> "Open Open Notes once to unlock it, then share again"
                streams.isNotEmpty() -> {
                    val problems = app.container.clipboard.addFiles(streams)
                    if (problems.size < streams.size) SyncWorker.runOnce(app)
                    problems.firstOrNull() ?: if (streams.size == 1) "Added to the clipboard" else "${streams.size} files added to the clipboard"
                }
                app.container.clipboard.add(text!!) -> {
                    // Pushes even if the process ends before the regular sync request runs.
                    SyncWorker.runOnce(app)
                    "Added to the clipboard"
                }
                else -> "This text is too long for the clipboard"
            }
            withContext(Dispatchers.Main) {
                Toast.makeText(app, message, Toast.LENGTH_SHORT).show()
                finish()
            }
        }
    }
}
