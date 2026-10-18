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
import com.example.opennotes.data.repo.NoteLockedException
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import android.graphics.BitmapFactory
import com.example.opennotes.data.repo.GallerySaver
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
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
        override suspend fun imageModel(id: String): Any? {
            val meta = attachmentStore.get(id) ?: return attachmentStore.file(id)
            if (!meta.encrypted) return attachmentStore.file(id)
            return runCatching { repo.attachmentBytes(id) }.getOrNull()
        }

        override suspend fun shareableFile(id: String): File? {
            val meta = attachmentStore.get(id) ?: return null
            if (!meta.encrypted) return attachmentStore.file(id)
            val bytes = runCatching { repo.attachmentBytes(id) }.getOrNull() ?: return null
            return attachmentStore.exportCopy(id, bytes, meta.fileName)
        }
    }

    private val lock = app.container.lock

    /** The note is locked and the session is not unlocked: show the lock screen instead of the editor. */
    var needsUnlock by mutableStateOf(false)
        private set

    private var sortChecked = false

    init {
        viewModelScope.launch {
            val entity = repo.getNote(noteId) ?: return@launch
            note = entity
            launch { app.container.settings.settings.collect { sortChecked = it.sortCheckedItems } }
            launch { repo.observeNote(noteId).collect { if (it != null) note = it } }
            // (Re)load whenever the lock session changes.
            launch {
                lock.isUnlocked.collect { unlocked ->
                    val current = repo.getNote(noteId) ?: return@collect
                    if (current.locked == null) {
                        if (editor == null) load()
                    } else if (unlocked) {
                        if (editor == null) load()
                    } else {
                        editor = null
                        needsUnlock = true
                    }
                }
            }
        }
    }

    private suspend fun load() {
        val document = try {
            repo.getDocument(noteId) ?: return
        } catch (_: NoteLockedException) {
            needsUnlock = true
            return
        }
        needsUnlock = false
        val state = EditorState(document, sortCheckedItems = { sortChecked })
        editor = state
        observe(state)
    }

    suspend fun unlock(password: String): Boolean = lock.unlock(password)

    val hasPassword = lock.hasPassword
    val passwordHint = lock.hint
    val sessionUnlocked = lock.isUnlocked

    /** Locks this note (the session must be unlocked). */
    fun lockNote() = viewModelScope.launch {
        save()
        repo.lockNote(noteId)
    }

    fun removeLock() = viewModelScope.launch {
        save()
        repo.removeLock(noteId)
    }

    suspend fun setPasswordAndLock(password: String, hint: String?) {
        lock.setPassword(password, hint)
        lockNote()
    }

    /** Saves and locks all locked notes again. */
    fun lockNow() = viewModelScope.launch {
        save()
        lock.lockNow()
    }

    @OptIn(FlowPreview::class)
    private fun observe(state: EditorState) {
        val changes = snapshotFlow { state.contentVersion }.drop(1)
        viewModelScope.launch {
            changes.debounce(400).collect { if (editor === state) save() }
        }
        viewModelScope.launch {
            changes.debounce(800).collect { state.recordHistory() }
        }
    }

    suspend fun save() {
        val state = editor ?: return
        try {
            repo.saveDocument(noteId, state.toDocument())
        } catch (_: NoteLockedException) {
            // The session was locked meanwhile; the last autosave already persisted the content.
        }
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
        repo.onAttachmentAdded(noteId)
    }

    /** A photo taken with the camera from the editor. */
    fun addCapturedPhoto(uri: Uri) = viewModelScope.launch {
        val attachment = runCatching { attachmentStore.import(noteId, uri) }.getOrNull() ?: return@launch
        editor?.insertAttachment(attachment.id)
        copyToGalleryIfEnabled(attachmentStore.file(attachment.id).readBytes(), attachment.mimeType)
        repo.onAttachmentAdded(noteId)
    }

    /** Pages from the document scanner, one JPEG each. */
    fun addScannedPages(pages: List<ByteArray>) = viewModelScope.launch {
        for (bytes in pages) {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            val attachment = attachmentStore.save(noteId, bytes, "image/jpeg", bounds.outWidth, bounds.outHeight)
            editor?.insertAttachment(attachment.id)
            copyToGalleryIfEnabled(bytes, "image/jpeg")
        }
        repo.onAttachmentAdded(noteId)
    }

    /** Honors the "save new photos to gallery" setting (for locked notes too). */
    private suspend fun copyToGalleryIfEnabled(bytes: ByteArray, mimeType: String) {
        if (!app.container.settings.settings.first().saveCapturesToGallery) return
        saveToGallery(bytes, mimeType)
    }

    private suspend fun saveToGallery(bytes: ByteArray, mimeType: String): Boolean {
        val extension = if (mimeType == "image/png") "png" else "jpg"
        return GallerySaver.saveImage(app, bytes, mimeType, "OpenNotes_${System.currentTimeMillis()}.$extension")
    }

    /** Saves an image attachment to the phone's gallery (decrypted if the note is locked). */
    suspend fun saveAttachmentToGallery(id: String): Boolean {
        val meta = attachmentStore.get(id) ?: return false
        val bytes = runCatching { repo.attachmentBytes(id) }.getOrNull() ?: return false
        return saveToGallery(bytes, meta.mimeType)
    }

    fun addDrawing(png: ByteArray, width: Int, height: Int) = viewModelScope.launch {
        val attachment = attachmentStore.save(noteId, png, "image/png", width, height)
        editor?.insertAttachment(attachment.id)
        repo.onAttachmentAdded(noteId)
    }

    /** Final save when leaving the editor; empty notes are discarded like in Apple Notes. */
    fun onClose() {
        if (closed) return
        closed = true
        val state = editor ?: return
        val document = state.toDocument()
        app.appScope.launch {
            runCatching { repo.saveDocument(noteId, document) }
            repo.discardIfEmpty(noteId)
        }
    }

    override fun onCleared() {
        // E.g. the detail pane switched to another note: save and drop the note if left empty.
        onClose()
    }
}
