package com.example.opennotes.ui.common

import android.text.format.DateFormat
import android.text.format.Formatter
import android.webkit.MimeTypeMap
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.InsertDriveFile
import androidx.compose.material.icons.automirrored.outlined.OpenInNew
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Audiotrack
import androidx.compose.material.icons.outlined.CloudDownload
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.FolderZip
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material.icons.outlined.Movie
import androidx.compose.material.icons.outlined.PictureAsPdf
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.ffi.TextPreview
import com.example.opennotes.ffi.downloadsForPreview
import com.example.opennotes.ffi.isTextFile
import com.example.opennotes.ffi.textPreview
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Date

/** A file in a note (`attachment`) or on the clipboard (`clip`) to preview (decision 0018). */
data class PreviewFile(
    val recordType: String,
    val id: String,
    val name: String,
    val mimeType: String,
    val byteSize: Long,
    val addedAt: Long,
)

/** An icon for a MIME type. */
fun fileIcon(mimeType: String): ImageVector = when {
    mimeType.startsWith("image/") -> Icons.Outlined.Image
    mimeType.startsWith("video/") -> Icons.Outlined.Movie
    mimeType.startsWith("audio/") -> Icons.Outlined.Audiotrack
    mimeType == "application/pdf" -> Icons.Outlined.PictureAsPdf
    mimeType.contains("zip") || mimeType.contains("compressed") || mimeType.contains("tar") -> Icons.Outlined.FolderZip
    mimeType.startsWith("text/") -> Icons.Outlined.Description
    else -> Icons.AutoMirrored.Outlined.InsertDriveFile
}

/** "PDF · 52 kB" – the type (from the extension, else the MIME type) and the size. */
fun fileDetails(context: android.content.Context, name: String, mimeType: String, byteSize: Long): String {
    val kind = name.substringAfterLast('.', "").takeIf { it.isNotEmpty() && it.length <= 5 && it != name }?.uppercase()
        ?: MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType)?.uppercase()
        ?: "File"
    return "$kind · ${Formatter.formatShortFileSize(context, byteSize)}"
}

/**
 * The preview of a file (spec/FORMAT.md, "Files"): name, type, size and date, the content of
 * text files (first megabyte), "Download" (save a copy with the system's file picker) and
 * "Open" (another app). With sync, files other than images are on the phone only once
 * downloaded; both buttons fetch them first, and text files up to 100 KB as the preview opens.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FilePreviewDialog(file: PreviewFile, onDismiss: () -> Unit) {
    val context = LocalContext.current
    val app = context.applicationContext as OpenNotesApp
    val container = app.container
    val scope = rememberCoroutineScope()
    val syncing by container.sync.account.collectAsState()
    /** Bumped when the bytes arrive, to read them again. */
    var version by remember { mutableIntStateOf(0) }
    var onDevice by remember { mutableStateOf<Boolean?>(null) }
    var text by remember { mutableStateOf<TextPreview?>(null) }
    var downloading by remember { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val isText = remember(file) { isTextFile(file.mimeType, file.name) }
    LaunchedEffect(file, version) {
        val bytes = container.attachments.readBytes(file.id)
        onDevice = bytes != null
        text = if (bytes != null && isText) withContext(Dispatchers.Default) { textPreview(bytes) } else null
    }
    // Small text files come along by themselves, so the preview can show them (decision 0019).
    LaunchedEffect(file) {
        if (container.sync.account.value == null || container.attachments.exists(file.id)) return@LaunchedEffect
        if (!downloadsForPreview(file.mimeType, file.name, file.byteSize)) return@LaunchedEffect
        downloading = true
        val result = runCatching { container.sync.downloadFile(file.recordType, file.id) }
        downloading = false
        result.onFailure { problem = "Download failed: ${it.message}" }
        version++
    }

    /** Runs [action] with the bytes, downloading them first if needed. */
    fun withBytes(action: suspend (ByteArray) -> Unit) = scope.launch {
        container.attachments.readBytes(file.id)?.let { return@launch action(it) }
        downloading = true
        problem = null
        val result = runCatching { container.sync.downloadFile(file.recordType, file.id) }
        downloading = false
        version++
        result.onFailure { problem = "Download failed: ${it.message}" }
        result.onSuccess { found ->
            if (!found) problem = "The file is not on the server yet. Try again once the device it comes from has synced."
        }
        container.attachments.readBytes(file.id)?.let { action(it) }
    }

    val saveLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(file.mimeType)) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        scope.launch {
            val bytes = container.attachments.readBytes(file.id) ?: return@launch
            val ok = withContext(Dispatchers.IO) {
                runCatching { context.contentResolver.openOutputStream(uri)?.use { it.write(bytes) } != null }.getOrDefault(false)
            }
            Toast.makeText(context, if (ok) "Saved" else "Could not save the file", Toast.LENGTH_SHORT).show()
        }
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(file.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    navigationIcon = {
                        IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Close") }
                    },
                )
            },
        ) { padding ->
            Column(
                Modifier
                    .padding(padding)
                    .fillMaxSize()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(fileIcon(file.mimeType), null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.primary)
                    Column(Modifier.padding(start = 16.dp)) {
                        Text(file.name, style = MaterialTheme.typography.titleMedium)
                        val date = DateFormat.getMediumDateFormat(context).format(Date(file.addedAt)) + ", " +
                            DateFormat.getTimeFormat(context).format(Date(file.addedAt))
                        Text(
                            fileDetails(context, file.name, file.mimeType, file.byteSize) + " · Added " + date,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Spacer(Modifier.height(16.dp))
                Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                    val preview = text
                    when {
                        downloading -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            CircularProgressIndicator()
                            Spacer(Modifier.height(12.dp))
                            Text("Downloading…")
                        }
                        preview != null -> Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = MaterialTheme.colorScheme.surfaceContainer,
                            modifier = Modifier.fillMaxSize(),
                        ) {
                            Column(Modifier.verticalScroll(rememberScrollState()).padding(12.dp)) {
                                SelectionContainer {
                                    Text(
                                        preview.text,
                                        fontFamily = FontFamily.Monospace,
                                        style = MaterialTheme.typography.bodySmall,
                                        modifier = Modifier.horizontalScroll(rememberScrollState()),
                                    )
                                }
                                if (preview.truncated) {
                                    Text(
                                        "The file is longer – this shows its first megabyte.",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.padding(top = 8.dp),
                                    )
                                }
                            }
                        }
                        else -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            val missing = onDevice == false
                            if (missing) Icon(Icons.Outlined.CloudDownload, null, Modifier.size(48.dp))
                            Spacer(Modifier.height(12.dp))
                            Text(
                                problem ?: when {
                                    onDevice == null -> ""
                                    missing && syncing != null ->
                                        "Not downloaded yet: this file is on your other devices and the sync server. Download it to open it here."
                                    missing -> "This file is not on this phone."
                                    else -> "There is no preview for this type of file. Open it with another app or download a copy."
                                },
                                textAlign = TextAlign.Center,
                                style = MaterialTheme.typography.bodyMedium,
                            )
                        }
                    }
                }
                val enabled = !downloading && (onDevice == true || syncing != null)
                Row(
                    Modifier.fillMaxWidth().padding(vertical = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterHorizontally),
                ) {
                    OutlinedButton(
                        enabled = enabled,
                        onClick = {
                            withBytes { _ ->
                                container.attachments.exportCopy(file.id, file.name)?.let {
                                    openAttachment(context, it, file.mimeType)
                                }
                            }
                        },
                    ) {
                        Icon(Icons.AutoMirrored.Outlined.OpenInNew, null, Modifier.size(18.dp))
                        Spacer(Modifier.size(8.dp))
                        Text("Open")
                    }
                    // Downloaded first, so the picker never leaves an empty file behind.
                    Button(enabled = enabled, onClick = { withBytes { saveLauncher.launch(file.name) } }) {
                        Icon(Icons.Outlined.Download, null, Modifier.size(18.dp))
                        Spacer(Modifier.size(8.dp))
                        Text("Download")
                    }
                }
            }
        }
    }
}
