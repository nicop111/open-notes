package com.example.opennotes.ui.editor

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.ContactsContract
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Redo
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.outlined.Checklist
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.material.icons.outlined.ContentCut
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material.icons.outlined.SelectAll
import androidx.compose.material.icons.outlined.Share
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.noteIdFromLink
import com.example.opennotes.ui.common.FolderPickerSheet
import com.example.opennotes.ui.common.NotePickerSheet
import com.example.opennotes.ui.common.formatFullDate
import com.example.opennotes.ui.common.FilePreviewDialog
import com.example.opennotes.ui.common.PreviewFile
import com.example.opennotes.ui.common.shareAttachment
import com.example.opennotes.ui.drawing.DrawingDialog
import com.example.opennotes.ui.scan.DocumentScannerDialog
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
fun NoteEditorScreen(
    noteId: String,
    focusOnOpen: Boolean,
    onBack: () -> Unit,
    onOpenNote: (String) -> Unit,
) {
    val context = LocalContext.current
    val app = context.applicationContext as OpenNotesApp
    val vm: NoteEditorViewModel = viewModel(key = "editor-$noteId") { NoteEditorViewModel(app, noteId) }
    val state = vm.editor
    val note = vm.note
    val scope = rememberCoroutineScope()
    val keyboard = LocalSoftwareKeyboardController.current
    val focusManager = LocalFocusManager.current

    var showFormatting by rememberSaveable { mutableStateOf(false) }
    var menuOpen by remember { mutableStateOf(false) }
    var showMove by remember { mutableStateOf(false) }
    var showSortChecked by remember { mutableStateOf(false) }
    var showLinkDialog by remember { mutableStateOf(false) }
    var showDrawing by remember { mutableStateOf(false) }
    /** Attachment id and image model of the photo shown full screen. */
    // The note's images (attachment ids) in the full screen viewer and the one it opened on.
    var viewingImages by remember { mutableStateOf<Pair<List<String>, Int>?>(null) }
    var croppingImage by remember { mutableStateOf<AttachmentEditorBlock?>(null) }
    /** The file whose preview is open (files other than images, decision 0018). */
    var previewing by remember { mutableStateOf<PreviewFile?>(null) }
    // The image being drawn on: its block, the upright image and whether it is a JPEG.
    var drawingOn by remember { mutableStateOf<Triple<AttachmentEditorBlock, android.graphics.Bitmap, Boolean>?>(null) }
    val drawOn: (AttachmentEditorBlock) -> Unit = { block ->
        scope.launch {
            val image = vm.uprightImage(block.attachmentId)
            if (image == null) {
                Toast.makeText(context, "Could not open the image", Toast.LENGTH_SHORT).show()
            } else {
                drawingOn = Triple(block, image.first, image.second)
            }
        }
    }
    var findOpen by remember { mutableStateOf(false) }
    val isLocked = note?.locked != null
    // The top bar slides out while scrolling down and back in when scrolling up.
    val topBarScroll = TopAppBarDefaults.enterAlwaysScrollBehavior()

    val close = {
        vm.onClose()
        onBack()
    }
    BackHandler(onBack = close)
    BackHandler(enabled = state?.selectionMode == true) { state?.endSelection() }
    // Selection can also start from a drag while typing; show the formatting tools for it.
    LaunchedEffect(state?.selectionMode) { if (state?.selectionMode == true) showFormatting = true }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { app.appScope.launch { vm.save() } }

    val pickImage = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) vm.addAttachment(uri)
    }
    var pendingCapture by remember { mutableStateOf<Uri?>(null) }
    val takePicture = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { saved ->
        val uri = pendingCapture
        if (saved && uri != null) vm.addCapturedPhoto(uri)
        pendingCapture = null
    }
    /** Takes a photo with the camera app and inserts it into the note. */
    fun capturePhoto() {
        val dir = java.io.File(context.cacheDir, "captures").apply { mkdirs() }
        val file = java.io.File(dir, "capture-${System.currentTimeMillis()}.jpg")
        val uri = androidx.core.content.FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        pendingCapture = uri
        runCatching { takePicture.launch(uri) }
            .onFailure { Toast.makeText(context, "No camera available", Toast.LENGTH_SHORT).show() }
    }
    var showScanner by remember { mutableStateOf(false) }
    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) vm.addAttachment(uri)
    }

    LaunchedEffect(state) {
        if (state != null && focusOnOpen) state.focusEnd()
    }

    fun share(markdown: Boolean) {
        scope.launch { vm.save() }
        val text = if (markdown) vm.markdown() else vm.plainText()
        val intent = Intent(Intent.ACTION_SEND).apply {
            type = if (markdown) "text/markdown" else "text/plain"
            putExtra(Intent.EXTRA_TEXT, text)
            putExtra(Intent.EXTRA_SUBJECT, note?.title.orEmpty())
        }
        context.startActivity(Intent.createChooser(intent, null))
    }

    Scaffold(
        modifier = Modifier.nestedScroll(topBarScroll.nestedScrollConnection),
        topBar = {
            if (state != null && state.selectionMode) {
                SelectionBar(
                    state = state,
                    onCopy = {
                        val clipboard = context.getSystemService(android.content.ClipboardManager::class.java)
                        clipboard.setPrimaryClip(android.content.ClipData.newPlainText("Note", state.selectedPlainText()))
                        Toast.makeText(context, "Copied", Toast.LENGTH_SHORT).show()
                    },
                )
                return@Scaffold
            }
            TopAppBar(
                scrollBehavior = topBarScroll,
                colors = TopAppBarDefaults.topAppBarColors(
                    containerColor = MaterialTheme.colorScheme.surface,
                    scrolledContainerColor = MaterialTheme.colorScheme.surface,
                ),
                title = {},
                navigationIcon = {
                    IconButton(onClick = close) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
                actions = {
                    com.example.opennotes.ui.update.UpdateIndicator()
                    com.example.opennotes.ui.sync.SyncIndicator()
                    if (state != null) {
                        IconButton(onClick = { state?.undo() }, enabled = state?.canUndo == true || state?.hasUnrecordedChanges == true) {
                            Icon(Icons.AutoMirrored.Filled.Undo, "Undo")
                        }
                        IconButton(onClick = { state?.redo() }, enabled = state?.canRedo == true) {
                            Icon(Icons.AutoMirrored.Filled.Redo, "Redo")
                        }
                        IconButton(onClick = { share(markdown = false) }) { Icon(Icons.Outlined.Share, "Share") }
                    }
                    Box {
                        IconButton(onClick = { menuOpen = true }) { Icon(Icons.Outlined.MoreVert, "More") }
                        DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                            val pinned = note?.pinned == true
                            DropdownMenuItem(
                                text = { Text(if (pinned) "Unpin note" else "Pin note") },
                                leadingIcon = { Icon(Icons.Outlined.PushPin, null) },
                                onClick = { menuOpen = false; vm.setPinned(!pinned) },
                            )
                            DropdownMenuItem(
                                text = { Text("Move to folder") },
                                leadingIcon = { Icon(Icons.AutoMirrored.Outlined.DriveFileMove, null) },
                                onClick = { menuOpen = false; showMove = true },
                            )
                            if (state != null) DropdownMenuItem(
                                text = { Text("Select paragraphs") },
                                leadingIcon = { Icon(Icons.Outlined.Checklist, null) },
                                onClick = {
                                    menuOpen = false
                                    focusManager.clearFocus()
                                    keyboard?.hide()
                                    state.startSelection()
                                    showFormatting = true
                                },
                            )
                            if (state != null) DropdownMenuItem(
                                text = { Text("Sort checked items") },
                                leadingIcon = { Icon(Icons.Outlined.Checklist, null) },
                                trailingIcon = {
                                    Text(
                                        when (state.noteSortChecked) { true -> "On"; false -> "Off"; null -> "Standard" },
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                },
                                onClick = { menuOpen = false; showSortChecked = true },
                            )
                            if (!isLocked) DropdownMenuItem(
                                text = { Text("Duplicate") },
                                leadingIcon = { Icon(Icons.Outlined.ContentCopy, null) },
                                onClick = { menuOpen = false; vm.duplicate(onOpenNote) },
                            )
                            if (state != null) DropdownMenuItem(
                                text = { Text("Send a copy (Open Notes file)") },
                                leadingIcon = { Icon(Icons.Outlined.Share, null) },
                                onClick = {
                                    menuOpen = false
                                    scope.launch {
                                        vm.save()
                                        // The note's files must be on the phone to go into the file.
                                        runCatching { app.container.sync.downloadAllFiles() }
                                        runCatching { app.container.sharing.exportNote(noteId) }
                                            .onSuccess { shareAttachment(context, it, BackupManifest.NOTE_MIME_TYPE) }
                                            .onFailure { Toast.makeText(context, "Could not share: ${it.message}", Toast.LENGTH_SHORT).show() }
                                    }
                                },
                            )
                            if (state != null) DropdownMenuItem(
                                text = { Text("Share as Markdown") },
                                leadingIcon = { Icon(Icons.Outlined.Share, null) },
                                onClick = { menuOpen = false; share(markdown = true) },
                            )
                            HorizontalDivider()
                            DropdownMenuItem(
                                text = { Text("Delete") },
                                leadingIcon = { Icon(Icons.Outlined.Delete, null) },
                                onClick = { menuOpen = false; vm.trash(onBack) },
                            )
                        }
                    }
                },
            )
        },
        bottomBar = {
            if (state != null) Column(
                Modifier
                    .navigationBarsPadding()
                    .imePadding(),
            ) {
                if (findOpen) FindBar(state)
                EditorToolbar(
                    state = state,
                    findOpen = findOpen,
                    onToggleFind = {
                        findOpen = !findOpen
                        if (!findOpen) state.findQuery = ""
                    },
                    showFormatting = showFormatting,
                    onToggleFormatting = { showFormatting = !showFormatting },
                    onPickImage = { pickImage.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
                    onPickFile = { pickFile.launch(arrayOf("*/*")) },
                    onScan = { showScanner = true },
                    onTakePhoto = ::capturePhoto,
                    onDraw = { showDrawing = true },
                    onLink = { showLinkDialog = true },
                    onOpenLink = { url ->
                        val target = noteIdFromLink(url)
                        if (target != null) {
                            scope.launch {
                                vm.save()
                                if (app.container.notes.getNote(target)?.let { it.deletedAt == null && it.trashedAt == null } == true) {
                                    onOpenNote(target)
                                } else {
                                    Toast.makeText(context, "The linked note was deleted", Toast.LENGTH_SHORT).show()
                                }
                            }
                        } else {
                            runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
                                .onFailure { Toast.makeText(context, "Can’t open link", Toast.LENGTH_SHORT).show() }
                        }
                    },
                )
            }
        },
    ) { padding ->
        if (vm.legacyLocked) {
            LegacyLockedNoteView(title = note?.title.orEmpty(), modifier = Modifier.padding(padding))
            return@Scaffold
        }
        if (state == null) return@Scaffold
        // The date above the note starts hidden and is revealed by scrolling up; tapping it
        // switches between the modified and the created date.
        val scrollState = rememberScrollState()
        var dateHeight by remember { mutableIntStateOf(0) }
        var showCreated by remember(note?.id) { mutableStateOf(false) }
        LaunchedEffect(note?.id, dateHeight) {
            if (dateHeight > 0 && scrollState.value == 0) scrollState.scrollTo(dateHeight)
        }
        BoxWithConstraints(
            Modifier
                .fillMaxSize()
                .padding(padding),
        ) {
            // Room below the note so even short notes can scroll the date out of view.
            val tapAreaHeight = maxOf(320.dp, maxHeight)
            Column(
                Modifier
                    .fillMaxSize()
                    .onGloballyPositioned { state.viewportInRoot = it.boundsInRoot() }
                    .verticalScroll(scrollState),
            ) {
                NoteEditor(
                    state = state,
                    scrollState = scrollState,
                    attachments = vm.attachments,
                    onOpenAttachment = { id ->
                        scope.launch {
                            val meta = vm.attachments.metadata(id)
                            if (meta == null || meta.mimeType.startsWith("image/")) {
                                val images = state.blocks.filterIsInstance<AttachmentEditorBlock>()
                                    .map { it.attachmentId }
                                    .filter { it == id || vm.attachments.metadata(it)?.mimeType?.startsWith("image/") != false }
                                viewingImages = images to images.indexOf(id).coerceAtLeast(0)
                            } else {
                                previewing = PreviewFile("attachment", id, meta.fileName, meta.mimeType, meta.byteSize, meta.createdAt)
                            }
                        }
                    },
                    onCropImage = { croppingImage = it },
                    onDrawOnImage = drawOn,
                    onSlashInsert = { id ->
                        when (id) {
                            "image" -> pickImage.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                            "file" -> pickFile.launch(arrayOf("*/*"))
                            "drawing" -> showDrawing = true
                            "link" -> showLinkDialog = true
                        }
                    },
                    onShareAttachment = { id ->
                        scope.launch {
                            val meta = vm.attachments.metadata(id)
                            vm.attachments.shareableFile(id)?.let { shareAttachment(context, it, meta?.mimeType ?: "*/*") }
                        }
                    },
                    header = {
                        note?.let {
                            Text(
                                if (showCreated) "Created ${formatFullDate(it.createdAt)}" else "Modified ${formatFullDate(it.updatedAt)}",
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                textAlign = TextAlign.Center,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .onSizeChanged { size -> dateHeight = size.height }
                                    .clickable(
                                        interactionSource = remember { MutableInteractionSource() },
                                        indication = null,
                                    ) { showCreated = !showCreated }
                                    .padding(top = 4.dp, bottom = 8.dp),
                            )
                        }
                    },
                    horizontalPadding = 20.dp,
                    modifier = Modifier
                        .fillMaxWidth()
                        .widthIn(max = 840.dp)
                        .align(Alignment.CenterHorizontally),
                )
                // Tapping below the content continues writing at the end, like a sheet of paper.
                Box(
                    Modifier
                        .fillMaxWidth()
                        .height(tapAreaHeight)
                        .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {
                            state.focusEnd()
                        },
                )
            }
        }
    }

    if (showSortChecked && state != null) {
        SortCheckedDialog(
            current = state.noteSortChecked,
            standard = vm.sortChecked,
            onPick = { state.chooseSortChecked(it); showSortChecked = false },
            onDismiss = { showSortChecked = false },
        )
    }
    if (showMove) {
        FolderPickerSheet(
            currentFolderId = note?.folderId,
            onPick = { folderId ->
                vm.moveTo(folderId)
                showMove = false
            },
            onDismiss = { showMove = false },
        )
    }
    if (showLinkDialog && state != null) {
        LinkDialog(
            initial = state.focusedField?.linkAtCursor().orEmpty(),
            onDismiss = { showLinkDialog = false },
            onConfirm = { url ->
                state.setLink(url)
                showLinkDialog = false
            },
        )
    }
    // "@" mentions: pick a person from the system contact picker (no contacts permission needed).
    val mentionRequest = state?.mentionRequest
    val pickContact = rememberLauncherForActivityResult(ActivityResultContracts.PickContact()) { uri ->
        val request = state?.mentionRequest ?: return@rememberLauncherForActivityResult
        val name = uri?.let {
            context.contentResolver.query(it, arrayOf(ContactsContract.Contacts.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        }
        if (name.isNullOrBlank()) state.mentionRequest = null else state.insertMention(request, name)
    }
    LaunchedEffect(mentionRequest) {
        if (mentionRequest != null) {
            runCatching { pickContact.launch(null) }.onFailure { state.mentionRequest = null }
        }
    }
    state?.formulaRequest?.let { request ->
        FormulaDialog(
            initial = request.source,
            existing = request.existing,
            onDismiss = { state.formulaRequest = null },
            onApply = { state.applyFormula(request, it) },
            onRemove = { state.removeFormula(request) },
        )
    }
    state?.noteLinkRequest?.let { request ->
        NotePickerSheet(
            excludeId = noteId,
            onPick = { id, title -> state.insertNoteLink(request, id, title) },
            onDismiss = { state.noteLinkRequest = null },
        )
    }
    if (showScanner) {
        DocumentScannerDialog(
            onDismiss = { showScanner = false },
            onDone = { pages ->
                showScanner = false
                vm.addScannedPages(pages)
            },
        )
    }
    if (showDrawing) {
        DrawingDialog(
            onDismiss = { showDrawing = false },
            onSave = { png, w, h ->
                vm.addDrawing(png, w, h)
                showDrawing = false
            },
        )
    }
    drawingOn?.let { (block, image, jpeg) ->
        DrawingDialog(
            background = image,
            jpeg = jpeg,
            onDismiss = { drawingOn = null },
            onSave = { bytes, w, h ->
                drawingOn = null
                val old = block.attachmentId
                scope.launch {
                    val shown = vm.replaceWithDrawing(block, bytes, jpeg, w, h)
                    // The drawing replaced the image: the viewer shows the new one in its place.
                    if (shown != null) {
                        viewingImages = viewingImages?.let { (ids, index) -> ids.map { if (it == old) shown else it } to index }
                    }
                }
            },
        )
    }
    croppingImage?.let { block ->
        ImageCropDialog(
            loadImage = { vm.attachmentBytes(block.attachmentId) },
            onApply = { corners ->
                croppingImage = null
                val old = block.attachmentId
                scope.launch {
                    val shown = vm.cropImage(block, corners)
                    if (shown == null) {
                        Toast.makeText(context, "Could not crop the image", Toast.LENGTH_SHORT).show()
                    } else {
                        // The crop replaced the image: the viewer shows the new one in its place.
                        viewingImages = viewingImages?.let { (ids, index) -> ids.map { if (it == old) shown else it } to index }
                    }
                }
            },
            onDismiss = { croppingImage = null },
        )
    }
    previewing?.let { FilePreviewDialog(it, onDismiss = { previewing = null }) }
    viewingImages?.let { (ids, index) ->
        ImageViewerDialog(
            images = ids,
            initial = index,
            loadModel = { vm.attachments.imageModel(it) },
            onDismiss = { viewingImages = null },
            onCrop = { id ->
                state?.blocks?.filterIsInstance<AttachmentEditorBlock>()?.firstOrNull { it.attachmentId == id }
                    ?.let { croppingImage = it }
            },
            onDraw = { id ->
                state?.blocks?.filterIsInstance<AttachmentEditorBlock>()?.firstOrNull { it.attachmentId == id }
                    ?.let(drawOn)
            },
            onSaveToGallery = { id ->
                scope.launch {
                    val saved = vm.saveAttachmentToGallery(id)
                    Toast.makeText(
                        context,
                        if (saved) "Saved to Pictures/Open Notes" else "Could not save the image",
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            },
        )
    }
}

/** Find in note: a field above the bottom bar; the search button in the bar closes it. */
@Composable
private fun FindBar(state: EditorState) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val matches = state.findMatches
    Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh) {
        Row(
            Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BasicTextField(
                value = state.findQuery,
                onValueChange = {
                    state.findQuery = it
                    state.findIndex = 0
                    state.revealCurrentMatch()
                },
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { state.findStep(1) }),
                decorationBox = { inner ->
                    if (state.findQuery.isEmpty()) {
                        Text("Find in note", style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    inner()
                },
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(focus),
            )
            if (state.findQuery.isNotEmpty()) {
                Text(
                    if (matches.isEmpty()) "0/0" else "${state.findIndex.mod(matches.size) + 1}/${matches.size}",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 4.dp),
                )
            }
            IconButton(onClick = { state.findStep(-1) }, enabled = matches.isNotEmpty()) {
                Icon(Icons.Filled.KeyboardArrowUp, "Previous match")
            }
            IconButton(onClick = { state.findStep(1) }, enabled = matches.isNotEmpty()) {
                Icon(Icons.Filled.KeyboardArrowDown, "Next match")
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SelectionBar(state: EditorState, onCopy: () -> Unit) {
    val hasSelection = state.selectedIds.isNotEmpty()
    TopAppBar(
        navigationIcon = { IconButton(onClick = state::endSelection) { Icon(Icons.Filled.Close, "Done selecting") } },
        title = {
            val count = state.selectedIds.size
            Text(if (count == 0) "Tap paragraphs to select" else "$count selected", style = MaterialTheme.typography.titleMedium)
        },
        actions = {
            IconButton(onClick = state::selectAll) { Icon(Icons.Outlined.SelectAll, "Select all") }
            IconButton(onClick = { onCopy(); state.deleteSelected() }, enabled = hasSelection) {
                Icon(Icons.Outlined.ContentCut, "Cut")
            }
            IconButton(onClick = onCopy, enabled = hasSelection) { Icon(Icons.Outlined.ContentCopy, "Copy") }
            IconButton(onClick = state::deleteSelected, enabled = hasSelection) { Icon(Icons.Outlined.Delete, "Delete") }
        },
    )
}

/** A note locked with the per-note lock of an older version; it is converted in Settings. */
@Composable
private fun LegacyLockedNoteView(title: String, modifier: Modifier = Modifier) {
    Column(
        modifier
            .fillMaxSize()
            .padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
    ) {
        Icon(Icons.Outlined.Lock, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(48.dp))
        Text(
            "This note was locked with an older version of the app.",
            style = MaterialTheme.typography.titleMedium,
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(top = 16.dp),
        )
        if (title.isNotBlank()) {
            Text(title, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Text(
            "Notes are no longer locked one by one – everything is encrypted now. Open Settings → " +
                "“Convert locked notes” and enter the old lock password to turn it into a normal note.",
            style = MaterialTheme.typography.bodyMedium,
            textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(top = 16.dp),
        )
    }
}

@Composable
private fun LinkDialog(initial: String, onDismiss: () -> Unit, onConfirm: (String?) -> Unit) {
    var url by remember { mutableStateOf(initial.ifEmpty { "https://" }) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(if (initial.isEmpty()) "Add link" else "Edit link") },
        text = {
            OutlinedTextField(
                value = url,
                onValueChange = { url = it },
                singleLine = true,
                label = { Text("URL") },
                modifier = Modifier.fillMaxWidth(),
            )
        },
        confirmButton = {
            TextButton(onClick = { onConfirm(url.trim().takeIf { it.isNotEmpty() && it != "https://" }) }) { Text("Save") }
        },
        dismissButton = {
            if (initial.isNotEmpty()) TextButton(onClick = { onConfirm(null) }) { Text("Remove") }
            else TextButton(onClick = onDismiss) { Text("Cancel") }
        },
    )
}

/** The note's own "sort checked items" choice: the setting ("Standard"), off or on. */
@Composable
private fun SortCheckedDialog(current: Boolean?, standard: Boolean, onPick: (Boolean?) -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Sort checked items") },
        text = {
            Column {
                Text(
                    "Move checked items to the bottom of their checklist in this note – handy for a shopping list, " +
                        "but not for every list.",
                    style = MaterialTheme.typography.bodyMedium,
                )
                Spacer(Modifier.height(8.dp))
                for ((value, label) in listOf(
                    null to "Standard (Settings: ${if (standard) "on" else "off"})",
                    false to "Off",
                    true to "On",
                )) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .selectable(current == value, role = Role.RadioButton) { onPick(value) }
                            .padding(vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(current == value, onClick = null)
                        Spacer(Modifier.width(12.dp))
                        Text(label, style = MaterialTheme.typography.bodyLarge)
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}
