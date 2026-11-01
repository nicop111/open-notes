package com.example.opennotes

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.getValue
import androidx.core.content.IntentCompat
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.text.Links
import com.example.opennotes.data.settings.Settings
import com.example.opennotes.ui.AppNavigation
import com.example.opennotes.ui.StartScreen
import com.example.opennotes.ui.theme.OpenNotesTheme
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch

/** A [FragmentActivity] so `BiometricPrompt` can ask for the fingerprint or screen lock. */
class MainActivity : FragmentActivity() {
    /** Notes to open once the UI is ready, e.g. created from a share intent. */
    private val openRequests = Channel<String>(Channel.BUFFERED)

    private val app get() = application as OpenNotesApp
    private val container get() = app.container

    /** Intents that arrived before the data was ready. */
    private val pendingIntents = mutableListOf<Intent>()

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null) handleIntent(intent)
        lifecycleScope.launch {
            app.startState.first { it == StartState.Ready }
            pendingIntents.toList().forEach(::handleIntent)
            pendingIntents.clear()
        }
        setContent {
            val settings by app.settings.settings.collectAsStateWithLifecycle(Settings())
            val start by app.startState.collectAsStateWithLifecycle()
            OpenNotesTheme(themeMode = settings.themeMode, colorTheme = settings.colorTheme, dynamicColor = settings.dynamicColor) {
                when (val state = start) {
                    StartState.Ready -> AppNavigation(openNoteRequests = openRequests.receiveAsFlow())
                    else -> StartScreen(state, onStartOver = app::startOver)
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        intent ?: return
        if (app.startState.value != StartState.Ready) {
            pendingIntents += intent
            return
        }
        when (intent.action) {
            ACTION_NEW_NOTE -> lifecycleScope.launch {
                openRequests.send(container.notes.createNote(folderId = null))
            }
            Intent.ACTION_VIEW -> intent.data?.let { importSharedNote(it) }
            Intent.ACTION_SEND -> lifecycleScope.launch {
                val shared = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
                if (shared != null && intent.type in NOTE_FILE_TYPES) {
                    importSharedNote(shared)
                    return@launch
                }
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

    /** Opens a ".opennote" file shared by another Open Notes user as a new note. */
    private fun importSharedNote(uri: Uri) {
        lifecycleScope.launch {
            runCatching { container.sharing.importNote(uri) }
                .onSuccess { openRequests.send(it) }
                .onFailure { Toast.makeText(this@MainActivity, it.message ?: "Could not import note", Toast.LENGTH_LONG).show() }
        }
    }

    private suspend fun createSharedNote(shared: String, streams: List<Uri>): String {
        val notes = container.notes
        // Text shared into the app counts as pasted: "Cleanup links" applies.
        val text = if (container.syncedSettings.current().cleanLinks) Links.cleanText(shared) else shared
        val base = if (text.isBlank()) NoteDocument.new() else NoteDocument.fromPlainText(text.trim())
        val id = notes.createNote(folderId = null, document = base)
        if (streams.isNotEmpty()) {
            val attachments = streams.mapNotNull { runCatching { container.attachments.import(id, it) }.getOrNull() }
            notes.saveDocument(id, base.copy(blocks = base.blocks + attachments.map { AttachmentBlock(attachmentId = it.id) }))
        }
        return id
    }

    companion object {
        private val NOTE_FILE_TYPES = setOf(BackupManifest.NOTE_MIME_TYPE, "application/zip", "application/octet-stream")
        const val ACTION_NEW_NOTE = "com.example.opennotes.action.NEW_NOTE"
    }
}
