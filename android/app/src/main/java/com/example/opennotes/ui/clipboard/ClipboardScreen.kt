package com.example.opennotes.ui.clipboard

import android.content.ClipData
import android.content.ClipboardManager
import android.view.HapticFeedbackConstants
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animate
import androidx.compose.animation.core.spring
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.outlined.ContentPaste
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Timer
import androidx.compose.material.icons.outlined.VerticalAlignTop
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.core.text.Links
import com.example.opennotes.data.settings.SyncedSettings
import com.example.opennotes.ffi.Clip
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.ln
import kotlin.math.roundToInt
import kotlin.math.sign
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Lifetimes offered for snippets (minutes), 1 minute to 24 hours. */
val ClipLifetimes = listOf(1, 5, 15, 30, 60, 120, 360, 720, 1440)

fun lifetimeLabel(minutes: Int): String = when {
    minutes % 60 == 0 && minutes >= 60 -> (minutes / 60).let { if (it == 1) "1 hour" else "$it hours" }
    minutes == 1 -> "1 minute"
    else -> "$minutes minutes"
}

/** Time left on a snippet: "45 s", "12 min", "2 h 5 min". */
fun countdown(msLeft: Long): String {
    val seconds = (msLeft.coerceAtLeast(0) + 999) / 1000
    val minutes = (seconds + 59) / 60
    return when {
        seconds < 60 -> "$seconds s"
        minutes < 60 -> "$minutes min"
        minutes % 60 == 0L -> "${minutes / 60} h"
        else -> "${minutes / 60} h ${minutes % 60} min"
    }
}

/**
 * The clipboard pinboard (decision 0010): boxes of text that expire. A tap copies the whole text,
 * a long press offers "Push to top" and "Delete", and swiping right pushes to the top.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ClipboardScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val app = context.applicationContext as OpenNotesApp
    val repo = app.container.clipboard
    val scope = rememberCoroutineScope()
    val clips by repo.clips.collectAsStateWithLifecycle(emptyList())
    val synced by app.container.syncedSettings.settings.collectAsStateWithLifecycle(SyncedSettings())
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(1000 - System.currentTimeMillis() % 1000)
            now = System.currentTimeMillis()
        }
    }
    val shown = clips.filter { it.expiresAt > now }
    var lifetimeMenu by remember { mutableStateOf(false) }
    var input by remember { mutableStateOf("") }
    val system = remember { context.getSystemService(ClipboardManager::class.java) }

    fun copy(clip: Clip) {
        // Android 13+ confirms copies itself.
        system.setPrimaryClip(ClipData.newPlainText("Open Notes", clip.text))
    }

    fun pasteFromSystem() {
        val text = system.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(context)?.toString()
        if (!text.isNullOrBlank()) scope.launch { repo.add(text) }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {
                    Column {
                        Text("Clipboard")
                        Text(
                            "Snippets disappear after ${lifetimeLabel(synced.clipLifetimeMinutes)}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                },
                navigationIcon = { IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                actions = {
                    com.example.opennotes.ui.sync.SyncIndicator()
                    Box {
                        IconButton(onClick = { lifetimeMenu = true }) { Icon(Icons.Outlined.Timer, "Keep snippets for") }
                        DropdownMenu(expanded = lifetimeMenu, onDismissRequest = { lifetimeMenu = false }) {
                            Text(
                                "Keep snippets for",
                                style = MaterialTheme.typography.labelLarge,
                                color = MaterialTheme.colorScheme.primary,
                                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                            )
                            for (minutes in ClipLifetimes) {
                                DropdownMenuItem(
                                    text = { Text(lifetimeLabel(minutes)) },
                                    leadingIcon = { RadioButton(selected = minutes == synced.clipLifetimeMinutes, onClick = null) },
                                    onClick = {
                                        lifetimeMenu = false
                                        scope.launch { app.container.syncedSettings.setClipLifetime(minutes) }
                                    },
                                )
                            }
                        }
                    }
                },
            )
        },
        bottomBar = {
            Surface(color = MaterialTheme.colorScheme.surfaceContainer) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .navigationBarsPadding()
                        .imePadding()
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedTextField(
                        value = input,
                        onValueChange = { input = it },
                        placeholder = { Text("Add text") },
                        maxLines = 4,
                        shape = RoundedCornerShape(24.dp),
                        modifier = Modifier.weight(1f),
                    )
                    if (input.isBlank()) {
                        IconButton(onClick = ::pasteFromSystem) { Icon(Icons.Outlined.ContentPaste, "Paste") }
                    } else {
                        IconButton(onClick = {
                            val text = input
                            input = ""
                            scope.launch { repo.add(text) }
                        }) { Icon(Icons.AutoMirrored.Filled.Send, "Add") }
                    }
                }
            }
        },
    ) { padding ->
        if (shown.isEmpty()) {
            Column(
                Modifier
                    .fillMaxSize()
                    .padding(padding)
                    .padding(32.dp),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(Icons.Outlined.ContentPaste, null, Modifier.size(48.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.height(16.dp))
                Text("No snippets", style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(8.dp))
                Text(
                    "Share text to “Clipboard” (Open Notes) or paste it here to have it on your other devices. " +
                        "Tap a snippet to copy it.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        } else {
            LazyColumn(
                Modifier.consumeWindowInsets(padding),
                contentPadding = PaddingValues(
                    start = 16.dp, end = 16.dp, top = padding.calculateTopPadding() + 8.dp,
                    bottom = padding.calculateBottomPadding() + 16.dp,
                ),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(shown, key = { it.id }) { clip ->
                    SwipeableClip(
                        clip = clip,
                        modifier = Modifier.animateItem(),
                        onPush = { scope.launch { repo.pushToTop(clip.id) } },
                        onDelete = { scope.launch { repo.delete(clip.id) } },
                    ) {
                        ClipCard(
                            clip = clip,
                            now = now,
                            onCopy = { copy(clip) },
                            onPush = { scope.launch { repo.pushToTop(clip.id) } },
                            onDelete = { scope.launch { repo.delete(clip.id) } },
                        )
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ClipCard(clip: Clip, now: Long, onCopy: () -> Unit, onPush: () -> Unit, onDelete: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Surface(
            shape = RoundedCornerShape(16.dp),
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier
                .fillMaxWidth()
                .combinedClickable(onClick = onCopy, onLongClick = { menu = true }, onLongClickLabel = "Options"),
        ) {
            Column(Modifier.padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 10.dp)) {
                val linkColor = MaterialTheme.colorScheme.primary
                val text = remember(clip.text, linkColor) { withLinks(clip.text.trimEnd(), linkColor) }
                Text(
                    text,
                    style = MaterialTheme.typography.bodyLarge,
                    maxLines = 8,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    Modifier
                        .align(Alignment.End)
                        .padding(top = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        Icons.Outlined.Timer, null,
                        Modifier.size(14.dp),
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Text(
                        countdown(clip.expiresAt - now),
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(start = 4.dp),
                    )
                }
            }
        }
        DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
            DropdownMenuItem(
                text = { Text("Push to top") },
                leadingIcon = { Icon(Icons.Outlined.VerticalAlignTop, null) },
                onClick = { menu = false; onPush() },
            )
            DropdownMenuItem(
                text = { Text("Delete") },
                leadingIcon = { Icon(Icons.Outlined.Delete, null) },
                onClick = { menu = false; onDelete() },
            )
        }
    }
}

/**
 * Swiping a snippet to the right pushes it to the top (it springs back), to the left deletes it
 * (it slides out). Like the note rows, the snippet follows the finger less the further it goes
 * and ticks where letting go would act.
 */
@Composable
private fun SwipeableClip(
    clip: Clip,
    modifier: Modifier,
    onPush: () -> Unit,
    onDelete: () -> Unit,
    content: @Composable () -> Unit,
) {
    val density = LocalDensity.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val pushPx = with(density) { 96.dp.toPx() }
    val deletePx = with(density) { 120.dp.toPx() }
    fun limit(towards: Float) = if (towards > 0f) pushPx * 1.6f else deletePx * 1.6f
    fun armed(value: Float) = value >= pushPx || value <= -deletePx
    var offset by remember(clip.id) { mutableFloatStateOf(0f) }
    var finger by remember(clip.id) { mutableFloatStateOf(0f) }
    var width by remember { mutableIntStateOf(0) }
    var animation by remember { mutableStateOf<Job?>(null) }
    fun resist(f: Float): Float {
        val l = limit(f)
        return sign(f) * l * (1f - exp(-abs(f) / l))
    }
    fun unresist(shown: Float): Float {
        val l = limit(shown)
        return -sign(shown) * l * ln(1f - (abs(shown) / l).coerceAtMost(0.99f))
    }
    Box(
        modifier
            .height(IntrinsicSize.Min)
            .onSizeChanged { width = it.width },
    ) {
        if (offset != 0f) {
            val pushing = offset > 0f
            Box(
                Modifier
                    .matchParentSize()
                    .background(
                        if (pushing) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.errorContainer,
                        RoundedCornerShape(16.dp),
                    )
                    .padding(horizontal = 24.dp),
                contentAlignment = if (pushing) Alignment.CenterStart else Alignment.CenterEnd,
            ) {
                if (pushing) {
                    Icon(Icons.Outlined.VerticalAlignTop, "Push to top", tint = MaterialTheme.colorScheme.onPrimaryContainer)
                } else {
                    Icon(Icons.Outlined.Delete, "Delete", tint = MaterialTheme.colorScheme.onErrorContainer)
                }
            }
        }
        Box(
            Modifier
                .offset { IntOffset(offset.roundToInt(), 0) }
                .draggable(
                    orientation = Orientation.Horizontal,
                    state = rememberDraggableState { delta ->
                        val before = offset
                        finger += delta
                        offset = resist(finger)
                        if (armed(offset) != armed(before)) {
                            view.performHapticFeedback(HapticFeedbackConstants.GESTURE_THRESHOLD_ACTIVATE)
                        }
                    },
                    onDragStarted = {
                        animation?.cancel()
                        finger = unresist(offset)
                    },
                    onDragStopped = {
                        val deleting = offset <= -deletePx
                        if (offset >= pushPx) onPush()
                        animation = scope.launch {
                            animate(
                                offset,
                                if (deleting) -width.toFloat() else 0f,
                                animationSpec = spring(stiffness = Spring.StiffnessMediumLow),
                            ) { value, _ -> offset = value }
                            if (deleting) onDelete()
                        }
                    },
                ),
        ) { content() }
    }
}

/** Picks the lifetime of snippets (Settings). */
@Composable
fun ClipLifetimeDialog(current: Int, onPick: (Int) -> Unit, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Keep snippets for") },
        text = {
            Column {
                for (minutes in ClipLifetimes) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .selectable(selected = minutes == current, onClick = { onPick(minutes) })
                            .padding(vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = minutes == current, onClick = null)
                        Text(lifetimeLabel(minutes), Modifier.padding(start = 16.dp))
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}

/** [text] with its web addresses as links that open in the browser (a tap elsewhere copies). */
private fun withLinks(text: String, color: Color): AnnotatedString = buildAnnotatedString {
    append(text)
    val style = TextLinkStyles(SpanStyle(color = color, textDecoration = TextDecoration.Underline))
    for (link in Links.find(text)) {
        addLink(LinkAnnotation.Url(link.url, style), link.start, link.end)
    }
}
