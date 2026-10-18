package com.example.opennotes.ui.scan

import android.graphics.Bitmap
import android.graphics.PointF
import android.widget.Toast
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.RotateRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.AddAPhoto
import androidx.compose.material.icons.outlined.PhotoCamera
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.core.content.FileProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import kotlin.math.min

/**
 * Built-in document scanner: photograph a page with the camera app, drag the four corners onto the
 * page edges, pick a filter, and repeat for more pages. The result is one straightened JPEG per page.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DocumentScannerDialog(onDismiss: () -> Unit, onDone: (pages: List<ByteArray>) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val pages = remember { mutableStateListOf<ByteArray>() }
    var photo by remember { mutableStateOf<Bitmap?>(null) }
    val corners = remember { mutableStateListOf<PointF>() }
    var filter by remember { mutableStateOf(ScanFilter.Document) }
    var busy by remember { mutableStateOf(false) }

    val captureFile = remember { File(File(context.cacheDir, "captures").apply { mkdirs() }, "scan.jpg") }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { saved ->
        if (!saved) {
            if (photo == null && pages.isEmpty()) onDismiss()
            return@rememberLauncherForActivityResult
        }
        busy = true
        scope.launch {
            val loaded = runCatching { withContext(Dispatchers.Default) { ScanImaging.loadOriented(captureFile) } }.getOrNull()
            if (loaded != null) {
                photo = loaded
                corners.clear()
                corners.addAll(ScanImaging.defaultCorners(loaded.width, loaded.height))
            } else {
                Toast.makeText(context, "Could not read the photo", Toast.LENGTH_SHORT).show()
            }
            busy = false
        }
    }

    fun takePhoto() {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.files", captureFile)
        runCatching { camera.launch(uri) }.onFailure {
            Toast.makeText(context, "No camera app available", Toast.LENGTH_SHORT).show()
            if (photo == null && pages.isEmpty()) onDismiss()
        }
    }

    LaunchedEffect(Unit) { takePhoto() }

    /** Straightens and filters the current photo, adding it to [pages]. */
    suspend fun keepCurrentPage() {
        val source = photo ?: return
        val outline = corners.map { PointF(it.x, it.y) }
        val bytes = withContext(Dispatchers.Default) {
            ScanImaging.toJpeg(ScanImaging.applyFilter(ScanImaging.straighten(source, outline), filter))
        }
        pages += bytes
        photo = null
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(if (pages.isEmpty()) "Scan document" else "Scan document · ${pages.size} saved") },
                    navigationIcon = { IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Cancel") } },
                    actions = {
                        TextButton(
                            enabled = !busy && (photo != null || pages.isNotEmpty()),
                            onClick = {
                                busy = true
                                scope.launch {
                                    keepCurrentPage()
                                    busy = false
                                    onDone(pages.toList())
                                }
                            },
                        ) { Text("Save") }
                    },
                )
            },
        ) { padding ->
            Column(
                Modifier
                    .fillMaxSize()
                    .padding(padding)
                    .navigationBarsPadding(),
            ) {
                Box(
                    Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .background(Color.Black),
                    contentAlignment = Alignment.Center,
                ) {
                    val current = photo
                    when {
                        busy -> CircularProgressIndicator()
                        current != null -> CornerEditor(current, corners)
                        else -> Text(
                            "Take a photo of the next page, or save.",
                            color = Color.White,
                            modifier = Modifier.padding(24.dp),
                        )
                    }
                }
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    ScanFilter.entries.forEach { option ->
                        FilterChip(selected = filter == option, onClick = { filter = option }, label = { Text(option.label) })
                    }
                }
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    OutlinedButton(onClick = ::takePhoto, enabled = !busy) {
                        Icon(Icons.Outlined.PhotoCamera, null)
                        Text(if (photo == null) "Take photo" else "Retake", Modifier.padding(start = 6.dp))
                    }
                    IconButton(
                        enabled = !busy && photo != null,
                        onClick = {
                            val source = photo ?: return@IconButton
                            busy = true
                            scope.launch {
                                val rotated = withContext(Dispatchers.Default) { ScanImaging.rotate(source, 90) }
                                photo = rotated
                                corners.clear()
                                corners.addAll(ScanImaging.defaultCorners(rotated.width, rotated.height))
                                busy = false
                            }
                        },
                    ) { Icon(Icons.AutoMirrored.Filled.RotateRight, "Rotate") }
                    OutlinedButton(
                        enabled = !busy && photo != null,
                        onClick = {
                            busy = true
                            scope.launch {
                                keepCurrentPage()
                                busy = false
                                takePhoto()
                            }
                        },
                    ) {
                        Icon(Icons.Outlined.AddAPhoto, null)
                        Text("Next page", Modifier.padding(start = 6.dp))
                    }
                }
            }
        }
    }
}

/** Where the fitted photo lies inside an area of the given size. */
private class Fit(areaWidth: Float, areaHeight: Float, photo: Bitmap) {
    val scale = min(areaWidth / photo.width, areaHeight / photo.height)
    private val left = (areaWidth - photo.width * scale) / 2f
    private val top = (areaHeight - photo.height * scale) / 2f
    fun toScreen(p: PointF) = Offset(left + p.x * scale, top + p.y * scale)
}

/** Shows the photo with a draggable quadrilateral marking the page. */
@Composable
private fun CornerEditor(photo: Bitmap, corners: MutableList<PointF>) {
    val handleRadius = with(LocalDensity.current) { 14.dp.toPx() }
    val touchRadius = with(LocalDensity.current) { 48.dp.toPx() }
    val accent = MaterialTheme.colorScheme.primary
    val image = remember(photo) { photo.asImageBitmap() }
    var dragging by remember { mutableStateOf(-1) }

    Box(
        Modifier
            .fillMaxSize()
            .padding(16.dp),
    ) {
        Image(image, contentDescription = "Photo", contentScale = ContentScale.Fit, modifier = Modifier.fillMaxSize())
        Canvas(
            Modifier
                .fillMaxSize()
                .pointerInput(photo) {
                    // Mapping is derived from this node's own size, so it always matches the drawing.
                    fun fit() = Fit(size.width.toFloat(), size.height.toFloat(), photo)
                    detectDragGestures(
                        onDragStart = { start ->
                            val f = fit()
                            dragging = corners.indices.minByOrNull { (f.toScreen(corners[it]) - start).getDistance() }
                                ?.takeIf { (f.toScreen(corners[it]) - start).getDistance() <= touchRadius } ?: -1
                        },
                        onDragEnd = { dragging = -1 },
                        onDragCancel = { dragging = -1 },
                        onDrag = { change, delta ->
                            if (dragging >= 0) {
                                change.consume()
                                val scale = fit().scale
                                val p = corners[dragging]
                                corners[dragging] = PointF(
                                    (p.x + delta.x / scale).coerceIn(0f, photo.width.toFloat()),
                                    (p.y + delta.y / scale).coerceIn(0f, photo.height.toFloat()),
                                )
                            }
                        },
                    )
                },
        ) {
            if (corners.size != 4) return@Canvas
            val fit = Fit(size.width, size.height, photo)
            val points = corners.map(fit::toScreen)
            val outline = Path().apply {
                moveTo(points[0].x, points[0].y)
                for (i in 1..3) lineTo(points[i].x, points[i].y)
                close()
            }
            drawPath(outline, accent.copy(alpha = 0.18f))
            drawPath(outline, accent, style = Stroke(width = 3.dp.toPx()))
            points.forEachIndexed { i, point ->
                drawCircle(Color.White, radius = handleRadius, center = point)
                drawCircle(accent, radius = handleRadius * if (i == dragging) 0.8f else 0.6f, center = point)
            }
        }
    }
}
