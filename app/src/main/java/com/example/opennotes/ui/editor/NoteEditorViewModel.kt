package com.example.opennotes.ui.editor

import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.export.MarkdownExporter
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.data.db.AttachmentEntity
import com.example.opennotes.data.db.NoteEntity
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.io.File

class NoteEditorViewModel(
    private val app: OpenNotesApp,
    val noteId: String,
) : ViewModel() {
    private val repo = app.container.notes
    private val attachmentStore = app.container.attachments

    var editor by mutableStateOf<EditorState?>(null)
        private set
    var note by mutableStateOf<NoteEntity?>(null)
        private set

    /** Saved when the screen closes and only then decides whether an empty note is discarded. */
    private var closed = false

    val attachments = object : AttachmentResolver {
        override suspend fun metadata(id: String): AttachmentEntity? = attachmentStore.get(id)
        override fun file(id: String): File = attachmentStore.file(id)
    }

    init {
        viewModelScope.launch {
            val entity = repo.getNote(noteId) ?: return@launch
            note = entity
            val settings = app.container.settings
            var sortChecked = false
            launch { settings.settings.collect { sortChecked = it.sortCheckedItems } }
            val state = EditorState(NoteCodec.decode(entity.content), sortCheckedItems = { sortChecked })
            editor = state
            observe(state)
            launch { repo.observeNote(noteId).collect { if (it != null) note = it } }
        }
    }

    @OptIn(FlowPreview::class)
    private fun observe(state: EditorState) {
        val changes = snapshotFlow { state.contentVersion }.drop(1)
        viewModelScope.launch {
            changes.debounce(400).collect { save() }
        }
        viewModelScope.launch {
            changes.debounce(800).collect { state.recordHistory() }
        }
    }

    suspend fun save() {
        val state = editor ?: return
        repo.saveDocument(noteId, state.toDocument())
    }

    fun setPinned(pinned: Boolean) = viewModelScope.launch { repo.setPinned(noteId, pinned) }

    fun moveTo(folderId: String?) = viewModelScope.launch { repo.moveToFolder(noteId, folderId) }

    fun trash(onDone: () -> Unit) = viewModelScope.launch {
        save()
        repo.trash(noteId)
        closed = true
        onDone()
    }

    fun duplicate(onDone: (String) -> Unit) = viewModelScope.launch {
        save()
        repo.duplicate(noteId)?.let(onDone)
    }

    fun markdown(): String {
        val state = editor ?: return ""
        return MarkdownExporter.export(state.toDocument())
    }

    fun plainText(): String = editor?.toDocument()?.plainText().orEmpty()

    fun addAttachment(uri: Uri) = viewModelScope.launch {
        val attachment = runCatching { attachmentStore.import(noteId, uri) }.getOrNull() ?: return@launch
        editor?.insertAttachment(attachment.id)
    }

    fun addDrawing(png: ByteArray, width: Int, height: Int) = viewModelScope.launch {
        val attachment = attachmentStore.save(noteId, png, "image/png", width, height)
        editor?.insertAttachment(attachment.id)
    }

    /** Final save when leaving the editor; empty notes are discarded like in Apple Notes. */
    fun onClose() {
        if (closed) return
        closed = true
        val state = editor ?: return
        val document = state.toDocument()
        app.appScope.launch {
            repo.saveDocument(noteId, document)
            repo.discardIfEmpty(noteId)
        }
    }

    override fun onCleared() {
        // Covers process-level teardown paths where onClose was not called (e.g. activity finish).
        if (!closed) {
            val state = editor
            if (state != null) runBlocking { repo.saveDocument(noteId, state.toDocument()) }
        }
    }
}
