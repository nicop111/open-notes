package com.example.opennotes.ui.editor

import android.net.Uri
import android.widget.Toast
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.export.MarkdownExporter
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.AttachmentBlock
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.toFfi
import com.example.opennotes.core.model.toModel
import com.example.opennotes.ffi.mergeDocuments
import com.example.opennotes.data.db.AttachmentEntity
import com.example.opennotes.data.db.NoteEntity
import com.example.opennotes.data.repo.LegacyLockedNoteException
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.PointF
import com.example.opennotes.ffi.cropOutputSize
import com.example.opennotes.ui.scan.ScanImaging
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import com.example.opennotes.data.repo.GallerySaver
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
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
        override suspend fun imageModel(id: String): Any? = attachmentStore.imageModel(id)
        override fun imageModels(id: String) = attachmentStore.imageModels(id)
        override fun isOnDevice(id: String): Boolean = attachmentStore.exists(id)
        override suspend fun shareableFile(id: String): File? {
            val meta = attachmentStore.get(id) ?: return null
            return attachmentStore.exportCopy(id, meta.fileName)
        }
    }

    /** The note is still locked by an older app version and must be converted in Settings first. */
    var legacyLocked by mutableStateOf(false)
        private set

    /** The synced "sort checked items" setting, which notes without their own choice follow. */
    var sortChecked by mutableStateOf(false)
        private set

    /** "Cleanup links" (synced setting): pasted addresses lose their tracking parameters. */
    private var cleanLinks = true

    /**
     * The document as last read from or written to the database. If the stored one differs when
     * saving, sync changed the note meanwhile and the edits are merged with it by block.
     */
    private var loaded: NoteDocument? = null

    /** [EditorState.contentVersion] at the last save: unsaved edits exist while it differs. */
    private var savedVersion = 0

    /**
     * Every attachment the note referred to since it was opened: the sweep leaves them alone,
     * and the bytes of those deleted meanwhile (kept for undo) go when the note closes.
     */
    private val sessionAttachments = mutableSetOf<String>()

    /** Deleted attachments undo brought back, and their copies. */
    private val revived = mutableMapOf<String, String>()

    private fun hold(vararg documents: NoteDocument?) {
        val ids = documents.filterNotNull().flatMap(::attachmentIds)
        sessionAttachments += ids
        repo.holdAttachments(ids)
    }

    /**
     * Saves [document] like [NotesRepository.saveDocument], first reviving deleted images undo
     * brought back, then deletes what the save dropped compared with [before] (removed, cropped
     * or drawn-on images) – bytes kept for undo while the note is open. Returns the saved
     * document.
     */
    private suspend fun store(document: NoteDocument, before: NoteDocument?, keepBytes: Boolean = true): NoteDocument {
        val replace = repo.reviveAttachments(noteId, document, revived)
        val saved = if (replace.isEmpty()) {
            document
        } else {
            editor?.remapAttachments(replace)
            document.copy(blocks = document.blocks.map { b ->
                if (b is AttachmentBlock) replace[b.attachmentId]?.let { b.copy(attachmentId = it) } ?: b else b
            })
        }
        hold(saved)
        repo.saveDocument(noteId, saved)
        if (before != null) {
            val now = attachmentIds(saved).toSet()
            repo.deleteUnusedAttachments(attachmentIds(before).filter { it !in now }, keepBytes)
        }
        return saved
    }

    /** Saves and reactions to stored changes run one at a time. */
    private val saveLock = Mutex()

    init {
        viewModelScope.launch {
            val entity = repo.getNote(noteId) ?: return@launch
            note = entity
            launch {
                app.container.syncedSettings.settings.collect {
                    sortChecked = it.sortCheckedItems
                    cleanLinks = it.cleanLinks
                }
            }
            launch {
                repo.observeNote(noteId).collect {
                    if (it == null) return@collect
                    note = it
                    onStoredChange(it)
                }
            }
            load()
        }
    }

    private suspend fun load() {
        val document = try {
            repo.getDocument(noteId) ?: return
        } catch (_: LegacyLockedNoteException) {
            legacyLocked = true
            return
        }
        show(document)
    }

    private fun show(document: NoteDocument) {
        val state = EditorState(document, sortCheckedItems = { sortChecked }, cleanLinks = { cleanLinks })
        hold(document)
        loaded = document
        savedVersion = state.contentVersion
        editor = state
        observe(state)
    }

    /** The note row changed: if it was another device (sync), show or merge its version. */
    private suspend fun onStoredChange(entity: NoteEntity) = saveLock.withLock {
        val state = editor ?: return@withLock
        val shown = loaded ?: return@withLock
        if (entity.locked != null || entity.deletedAt != null) return@withLock
        // Our own saves set `loaded` before writing, so they end here.
        if (entity.content == NoteCodec.encode(shown)) return@withLock
        if (state.contentVersion != savedVersion) saveLocked() else show(NoteCodec.decode(entity.content))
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

    suspend fun save() = saveLock.withLock { saveLocked() }

    private suspend fun saveLocked() {
        val state = editor ?: return
        val version = state.contentVersion
        val edited = state.toDocument()
        hold(edited, loaded)
        try {
            val stored = repo.getDocument(noteId)
            val base = loaded
            if (stored != null && base != null && NoteCodec.encode(stored) != NoteCodec.encode(base)) {
                // Sync changed the note while it was edited: keep both, merged by block.
                val merged = store(mergeDocuments(base.toFfi(), edited.toFfi(), stored.toFfi()).toModel(), stored)
                loaded = merged
                if (editor === state) show(merged)
                return
            }
            val saved = store(edited, stored)
            if (editor === state) {
                loaded = saved
                savedVersion = version
            }
        } catch (_: LegacyLockedNoteException) {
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
        val attachment = import(uri) ?: return@launch
        editor?.insertAttachment(attachment.id)
    }

    /** Stores the file behind [uri]; a toast says why if it can't (e.g. over 100 MB). */
    private suspend fun import(uri: Uri) = runCatching { attachmentStore.import(noteId, uri) }
        .onFailure { Toast.makeText(app, it.message ?: "Could not add the file", Toast.LENGTH_LONG).show() }
        .getOrNull()

    /** A photo taken with the camera from the editor. */
    fun addCapturedPhoto(uri: Uri) = viewModelScope.launch {
        val attachment = import(uri) ?: return@launch
        editor?.insertAttachment(attachment.id)
        attachmentStore.readBytes(attachment.id)?.let { copyToGalleryIfEnabled(it, attachment.mimeType) }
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
    }

    /** Honors the "save new photos to gallery" setting. */
    private suspend fun copyToGalleryIfEnabled(bytes: ByteArray, mimeType: String) {
        if (!app.container.settings.settings.first().saveCapturesToGallery) return
        saveToGallery(bytes, mimeType)
    }

    private suspend fun saveToGallery(bytes: ByteArray, mimeType: String): Boolean {
        val extension = if (mimeType == "image/png") "png" else "jpg"
        return GallerySaver.saveImage(app, bytes, mimeType, "OpenNotes_${System.currentTimeMillis()}.$extension")
    }

    /** Saves an image attachment (decrypted) to the phone's gallery. */
    suspend fun saveAttachmentToGallery(id: String): Boolean {
        val meta = attachmentStore.get(id) ?: return false
        val bytes = runCatching { repo.attachmentBytes(id) }.getOrNull() ?: return false
        return saveToGallery(bytes, meta.mimeType)
    }

    /** The plain bytes of an attachment. */
    suspend fun attachmentBytes(id: String): ByteArray? = attachmentStore.readBytes(id)

    /**
     * Crops an image block (FORMAT.md, "Cropping images"): the cut-out of the image ([corners]:
     * x, y of top left, top right, bottom right, bottom left in pixels of the upright image)
     * replaces it as a new attachment (JPEG stays JPEG, everything else becomes PNG). The note is
     * saved and the old image deleted unless another note uses it. Returns the new attachment,
     * or `null` if the image could not be cropped.
     */
    suspend fun cropImage(block: AttachmentEditorBlock, corners: List<Long>): String? {
        val state = editor ?: return null
        val old = block.attachmentId
        val cropped = withContext(Dispatchers.Default) {
            runCatching {
                val bytes = checkNotNull(attachmentStore.readBytes(old)) { "The image is missing" }
                val jpeg = attachmentStore.get(old)?.mimeType == "image/jpeg"
                val (width, height) = cropOutputSize(corners).map { it.toInt() }
                val source = ScanImaging.decodeUpright(bytes)
                val points = corners.chunked(2).map { (x, y) -> PointF(x.toFloat(), y.toFloat()) }
                val result = ScanImaging.crop(source, points, width, height)
                source.recycle()
                val encoded = if (jpeg) ScanImaging.toJpeg(result, quality = 90) else ScanImaging.toPng(result)
                result.recycle()
                Triple(encoded, if (jpeg) "image/jpeg" else "image/png", width to height)
            }.getOrNull()
        } ?: return null
        val (bytes, mimeType, size) = cropped
        val attachment = attachmentStore.save(noteId, bytes, mimeType, size.first, size.second)
        // Undoable: the old image's bytes stay until the note closes (decision 0015).
        state.updateImage(block) { attachmentId = attachment.id }
        // The save deletes the old image (its bytes stay for undo until the note closes).
        save()
        return attachment.id
    }

    /** The upright image of an attachment at full size and whether it is a JPEG (for drawing on it). */
    suspend fun uprightImage(id: String): Pair<Bitmap, Boolean>? = withContext(Dispatchers.Default) {
        runCatching {
            val bytes = checkNotNull(attachmentStore.readBytes(id))
            ScanImaging.decodeUpright(bytes) to (attachmentStore.get(id)?.mimeType == "image/jpeg")
        }.getOrNull()
    }

    /**
     * The image of [block] with a drawing baked in ([bytes], FORMAT.md "Drawing on images")
     * replaces it like a crop: a new attachment, undoable; the save deletes the old one. Returns
     * the new attachment id.
     */
    suspend fun replaceWithDrawing(block: AttachmentEditorBlock, bytes: ByteArray, jpeg: Boolean, width: Int, height: Int): String? {
        val state = editor ?: return null
        val attachment = attachmentStore.save(noteId, bytes, if (jpeg) "image/jpeg" else "image/png", width, height)
        state.updateImage(block) { attachmentId = attachment.id }
        save()
        return attachment.id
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
        val before = loaded
        app.appScope.launch {
            saveLock.withLock {
                runCatching { store(document, runCatching { repo.getDocument(noteId) }.getOrNull() ?: before, keepBytes = false) }
            }
            repo.discardIfEmpty(noteId)
            // Undo ends with the editor: drop the bytes kept for it.
            val held = sessionAttachments.toList()
            repo.forgetDeletedAttachmentBytes(held)
            repo.releaseAttachments(held)
        }
    }

    override fun onCleared() {
        // E.g. the detail pane switched to another note: save and drop the note if left empty.
        onClose()
    }
}

private fun attachmentIds(document: NoteDocument): List<String> =
    document.blocks.filterIsInstance<AttachmentBlock>().map { it.attachmentId }
