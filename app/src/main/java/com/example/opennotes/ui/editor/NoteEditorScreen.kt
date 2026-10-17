package com.example.opennotes.ui.editor

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import androidx.activity.result.IntentSenderRequest
import com.google.android.gms.common.moduleinstall.ModuleInstall
import com.google.android.gms.common.moduleinstall.ModuleInstallRequest
import com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions
import com.google.mlkit.vision.documentscanner.GmsDocumentScanning
import com.google.mlkit.vision.documentscanner.GmsDocumentScanningResult
import android.net.Uri
import android.provider.ContactsContract
import android.widget.Toast
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.noteIdFromLink
import com.example.opennotes.ui.common.NotePickerSheet
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Checklist
import androidx.compose.material.icons.outlined.SelectAll
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.outlined.Lock
import androidx.compose.material.icons.outlined.LockOpen
import androidx.compose.material3.FilledTonalButton
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.ui.common.PasswordDialog
import com.example.opennotes.ui.common.SetPasswordDialog
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.outlined.Search
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Redo
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.outlined.ContentCopy
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.automirrored.outlined.DriveFileMove
import androidx.compose.material.icons.outlined.MoreVert
import androidx.compose.material.icons.outlined.PushPin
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
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.viewmodel.compose.viewModel
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.ui.common.FolderPickerSheet
import com.example.opennotes.ui.common.formatFullDate
import com.example.opennotes.ui.common.shareAttachment
import com.example.opennotes.ui.common.openAttachment
import com.example.opennotes.ui.drawing.DrawingDialog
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
    var showLinkDialog by remember { mutableStateOf(false) }
    var showDrawing by remember { mutableStateOf(false) }
    var viewingImage by remember { mutableStateOf<Any?>(null) }
    var findOpen by remember { mutableStateOf(false) }
    var lockStep by remember { mutableStateOf<LockStep?>(null) }
    val hasPassword by vm.hasPassword.collectAsStateWithLifecycle(false)
    val passwordHint by vm.passwordHint.collectAsStateWithLifecycle(null)
    val sessionUnlocked by vm.sessionUnlocked.collectAsStateWithLifecycle()
    val isLocked = note?.locked != null

    fun startLocking() {
        lockStep = when {
            !hasPassword -> LockStep.SetPassword
            !sessionUnlocked -> LockStep.EnterPasswordToLock
            else -> {
                vm.lockNote()
                null
            }
        }
    }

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
    // Fallback when the ML Kit scanner is not available (no Play services or module not downloaded).
    var pendingCapture by remember { mutableStateOf<Uri?>(null) }
    val takePicture = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { saved ->
        val uri = pendingCapture
        if (saved && uri != null) vm.addAttachment(uri)
        pendingCapture = null
    }
    fun capturePhoto() {
        val dir = java.io.File(context.cacheDir, "captures").apply { mkdirs() }
        val file = java.io.File(dir, "capture-${System.currentTimeMillis()}.jpg")
        val uri = androidx.core.content.FileProvider.getUriForFile(context, "${context.packageName}.files", file)
        pendingCapture = uri
        runCatching { takePicture.launch(uri) }
            .onFailure { Toast.makeText(context, "No camera available", Toast.LENGTH_SHORT).show() }
    }
    val scanLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) { result ->
        if (result.resultCode != Activity.RESULT_OK) {
            // The scanner's own UI can fail too (e.g. its module could not be downloaded offline).
            if (result.resultCode != Activity.RESULT_CANCELED) capturePhoto()
            return@rememberLauncherForActivityResult
        }
        val scan = GmsDocumentScanningResult.fromActivityResultIntent(result.data)
        scan?.pages?.forEach { page -> vm.addAttachment(page.imageUri) }
    }
    fun startScan() {
        val activity = context.findActivity() ?: return
        val options = GmsDocumentScannerOptions.Builder()
            .setGalleryImportAllowed(true)
            .setPageLimit(20)
            .setResultFormats(GmsDocumentScannerOptions.RESULT_FORMAT_JPEG)
            .setScannerMode(GmsDocumentScannerOptions.SCANNER_MODE_FULL)
            .build()
        val scanner = GmsDocumentScanning.getClient(options)
        val modules = ModuleInstall.getClient(context)
        modules.areModulesAvailable(scanner)
            .addOnSuccessListener { availability ->
                if (availability.areModulesAvailable()) {
                    scanner.getStartScanIntent(activity)
                        .addOnSuccessListener { sender -> scanLauncher.launch(IntentSenderRequest.Builder(sender).build()) }
                        .addOnFailureListener { capturePhoto() }
                } else {
                    // Download the scanner for next time and take a plain photo now (works offline).
                    modules.installModules(ModuleInstallRequest.newBuilder().addApi(scanner).build())
                    Toast.makeText(context, "Document scanner is being installed; using the camera for now", Toast.LENGTH_SHORT).show()
                    capturePhoto()
                }
            }
            .addOnFailureListener { capturePhoto() }
    }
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
            if (findOpen && state != null) {
                FindBar(state, onClose = {
                    findOpen = false
                    state.findQuery = ""
                })
                return@Scaffold
            }
            TopAppBar(
                colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.surface),
                title = {},
                navigationIcon = {
                    IconButton(onClick = close) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                },
                actions = {
                    if (isLocked && state != null) {
                        IconButton(onClick = { vm.lockNow() }) { Icon(Icons.Outlined.LockOpen, "Lock now") }
                    }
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
                            if (state != null) {
                                DropdownMenuItem(
                                    text = { Text(if (isLocked) "Remove lock" else "Lock note") },
                                    leadingIcon = { Icon(if (isLocked) Icons.Outlined.LockOpen else Icons.Outlined.Lock, null) },
                                    onClick = {
                                        menuOpen = false
                                        if (isLocked) vm.removeLock() else startLocking()
                                    },
                                )
                            }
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
                                text = { Text("Find in note") },
                                leadingIcon = { Icon(Icons.Outlined.Search, null) },
                                onClick = { menuOpen = false; findOpen = true },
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
            if (state != null) {
                EditorToolbar(
                    state = state,
                    showFormatting = showFormatting,
                    onToggleFormatting = { showFormatting = !showFormatting },
                    onPickImage = { pickImage.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) },
                    onPickFile = { pickFile.launch(arrayOf("*/*")) },
                    onScan = ::startScan,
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
                    keyboardVisible = WindowInsets.isImeVisible,
                    onHideKeyboard = {
                        keyboard?.hide()
                        focusManager.clearFocus()
                    },
                    modifier = Modifier
                        .navigationBarsPadding()
                        .imePadding(),
                )
            }
        },
    ) { padding ->
        if (vm.needsUnlock) {
            LockedNoteView(
                title = note?.title.orEmpty(),
                onView = { lockStep = LockStep.EnterPasswordToView },
                modifier = Modifier.padding(padding),
            )
            return@Scaffold
        }
        if (state == null) return@Scaffold
        Column(
            Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(rememberScrollState()),
        ) {
            NoteEditor(
                state = state,
                attachments = vm.attachments,
                onOpenAttachment = { id ->
                    scope.launch {
                        val meta = vm.attachments.metadata(id)
                        if (meta == null || meta.mimeType.startsWith("image/")) {
                            viewingImage = vm.attachments.imageModel(id)
                        } else {
                            vm.attachments.shareableFile(id)?.let { openAttachment(context, it, meta.mimeType) }
                        }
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
                            formatFullDate(it.updatedAt),
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(bottom = 8.dp),
                        )
                    }
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .widthIn(max = 840.dp)
                    .align(Alignment.CenterHorizontally)
                    .padding(horizontal = 20.dp),
            )
            // Tapping below the content continues writing at the end, like a sheet of paper.
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(320.dp)
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) {
                        state.focusEnd()
                    },
            )
        }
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
    state?.noteLinkRequest?.let { request ->
        NotePickerSheet(
            excludeId = noteId,
            onPick = { id, title -> state.insertNoteLink(request, id, title) },
            onDismiss = { state.noteLinkRequest = null },
        )
    }
    when (lockStep) {
        LockStep.SetPassword -> SetPasswordDialog(
            onDismiss = { lockStep = null },
            onConfirm = { password, hint ->
                lockStep = null
                scope.launch { vm.setPasswordAndLock(password, hint) }
            },
        )
        LockStep.EnterPasswordToLock -> PasswordDialog(hint = passwordHint, onDismiss = { lockStep = null }) { password ->
            vm.unlock(password).also { ok ->
                if (ok) {
                    lockStep = null
                    vm.lockNote()
                }
            }
        }
        LockStep.EnterPasswordToView -> PasswordDialog(hint = passwordHint, onDismiss = { lockStep = null }) { password ->
            vm.unlock(password).also { ok -> if (ok) lockStep = null }
        }
        null -> {}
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
    viewingImage?.let { model ->
        ImageViewerDialog(model = model, onDismiss = { viewingImage = null })
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun FindBar(state: EditorState, onClose: () -> Unit) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    val matches = state.findMatches
    TopAppBar(
        navigationIcon = { IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Close find") } },
        title = {
            BasicTextField(
                value = state.findQuery,
                onValueChange = {
                    state.findQuery = it
                    state.findIndex = 0
                },
                singleLine = true,
                textStyle = MaterialTheme.typography.titleMedium.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { state.findStep(0) }),
                decorationBox = { inner ->
                    if (state.findQuery.isEmpty()) {
                        Text("Find in note", style = MaterialTheme.typography.titleMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    inner()
                },
                modifier = Modifier
                    .fillMaxWidth()
                    .focusRequester(focus),
            )
        },
        actions = {
            if (state.findQuery.isNotEmpty()) {
                Text(
                    if (matches.isEmpty()) "0/0" else "${state.findIndex.mod(matches.size) + 1}/${matches.size}",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            IconButton(onClick = { state.findStep(-1) }, enabled = matches.isNotEmpty()) {
                Icon(Icons.Filled.KeyboardArrowUp, "Previous match")
            }
            IconButton(onClick = { state.findStep(1) }, enabled = matches.isNotEmpty()) {
                Icon(Icons.Filled.KeyboardArrowDown, "Next match")
            }
        },
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SelectionBar(state: EditorState, onCopy: () -> Unit) {
    TopAppBar(
        navigationIcon = { IconButton(onClick = state::endSelection) { Icon(Icons.Filled.Close, "Done selecting") } },
        title = {
            val count = state.selectedIds.size
            Text(if (count == 0) "Tap paragraphs to select" else "$count selected", style = MaterialTheme.typography.titleMedium)
        },
        actions = {
            IconButton(onClick = state::selectAll) { Icon(Icons.Outlined.SelectAll, "Select all") }
            IconButton(onClick = onCopy, enabled = state.selectedIds.isNotEmpty()) { Icon(Icons.Outlined.ContentCopy, "Copy") }
            IconButton(onClick = state::deleteSelected, enabled = state.selectedIds.isNotEmpty()) { Icon(Icons.Outlined.Delete, "Delete") }
        },
    )
}

private enum class LockStep { SetPassword, EnterPasswordToLock, EnterPasswordToView }

@Composable
private fun LockedNoteView(title: String, onView: () -> Unit, modifier: Modifier = Modifier) {
    Column(
        modifier
            .fillMaxSize()
            .padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
    ) {
        Icon(Icons.Outlined.Lock, null, tint = MaterialTheme.colorScheme.primary, modifier = Modifier.size(48.dp))
        Text(
            "This note is locked.",
            style = MaterialTheme.typography.titleLarge,
            modifier = Modifier.padding(top = 16.dp),
        )
        if (title.isNotBlank()) {
            Text(title, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        FilledTonalButton(onClick = onView, modifier = Modifier.padding(top = 24.dp)) { Text("View Note") }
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

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
