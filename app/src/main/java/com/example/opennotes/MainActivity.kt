package com.example.opennotes

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.core.content.IntentCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.ui.AppNavigation
import com.example.opennotes.ui.theme.OpenNotesTheme
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    /** Notes to open once the UI is ready, e.g. created from a share intent. */
    private val openRequests = Channel<String>(Channel.BUFFERED)

    private val container get() = (application as OpenNotesApp).container

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) handleIntent(intent)
        setContent {
            val settings by container.settings.settings.collectAsStateWithLifecycle(Settings())
            OpenNotesTheme(themeMode = settings.themeMode, dynamicColor = settings.dynamicColor) {
                AppNavigation(openNoteRequests = openRequests.receiveAsFlow())
            }
        }
    }

    override fun onStart() {
        super.onStart()
        container.lock.onAppForegrounded()
    }

    override fun onStop() {
        super.onStop()
        if (!isChangingConfigurations) container.lock.onAppBackgrounded()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        intent ?: return
        when (intent.action) {
            ACTION_NEW_NOTE -> lifecycleScope.launch {
                openRequests.send(container.notes.createNote(folderId = null))
            }
            Intent.ACTION_SEND -> lifecycleScope.launch {
                val text = listOfNotNull(
                    intent.getStringExtra(Intent.EXTRA_SUBJECT),
                    intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString(),
                ).distinct().joinToString("\n")
                val stream = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                openRequests.send(createSharedNote(text, listOfNotNull(stream)))
            }
            Intent.ACTION_SEND_MULTIPLE -> lifecycleScope.launch {
                val streams = IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
                val text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString().orEmpty()
                openRequests.send(createSharedNote(text, streams))
            }
        }
    }

    private suspend fun createSharedNote(text: String, streams: List<Uri>): String {
        val notes = container.notes
        val base = if (text.isBlank()) NoteDocument.new() else NoteDocument.fromPlainText(text.trim())
        val id = notes.createNote(folderId = null, document = base)
        if (streams.isNotEmpty()) {
            val attachments = streams.mapNotNull { runCatching { container.attachments.import(id, it) }.getOrNull() }
            notes.saveDocument(id, base.copy(blocks = base.blocks + attachments.map { AttachmentBlock(attachmentId = it.id) }))
        }
        return id
    }

    companion object {
        const val ACTION_NEW_NOTE = "com.example.opennotes.action.NEW_NOTE"
    }
}
