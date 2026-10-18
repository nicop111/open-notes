package com.example.opennotes.ui.drawing

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Undo
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asAndroidPath
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.ByteArrayOutputStream

private data class InkStroke(val points: List<Offset>, val color: Color, val width: Float)

private val inkColors = listOf(
    Color(0xFF1C1B1F), Color(0xFF1E66F5), Color(0xFFD20F39), Color(0xFF40A02B), Color(0xFFDF8E1D), Color(0xFF8839EF),
)

/**
 * A simple sketch pad. The drawing is stored as a PNG attachment (on a white "paper" background)
 * so it can be displayed by any client without a custom vector format.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DrawingDialog(onDismiss: () -> Unit, onSave: (png: ByteArray, width: Int, height: Int) -> Unit) {
    val strokes = remember { mutableStateListOf<InkStroke>() }
    var current by remember { mutableStateOf<List<Offset>>(emptyList()) }
    var color by remember { mutableStateOf(inkColors.first()) }
    var width by remember { mutableStateOf(6f) }
    var size by remember { mutableStateOf(IntSize.Zero) }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text("Drawing") },
                    navigationIcon = { IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Cancel") } },
                    actions = {
                        IconButton(onClick = { strokes.removeLastOrNull() }, enabled = strokes.isNotEmpty()) {
                            Icon(Icons.AutoMirrored.Filled.Undo, "Undo stroke")
                        }
                        IconButton(onClick = { strokes.clear() }, enabled = strokes.isNotEmpty()) {
                            Icon(Icons.Outlined.Delete, "Clear")
                        }
                        TextButton(
                            onClick = {
                                val (png, w, h) = render(strokes, size)
                                onSave(png, w, h)
                            },
                            enabled = strokes.isNotEmpty() && size.width > 0,
                        ) { Text("Done") }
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
                Canvas(
                    Modifier
                        .weight(1f)
                        .fillMaxWidth()
                        .padding(12.dp)
                        .clip(RoundedCornerShape(16.dp))
                        .background(Color.White)
                        .onSizeChanged { size = it }
                        .pointerInput(color, width) {
                            detectDragGestures(
                                onDragStart = { current = listOf(it) },
                                onDrag = { change, _ -> current = current + change.position },
                                onDragEnd = {
                                    if (current.isNotEmpty()) strokes += InkStroke(current, color, width)
                                    current = emptyList()
                                },
                                onDragCancel = { current = emptyList() },
                            )
                        },
                ) {
                    for (stroke in strokes) drawPath(stroke.points.toPath(), stroke.color, style = stroke.toStyle())
                    if (current.isNotEmpty()) {
                        drawPath(current.toPath(), color, style = Stroke(width, cap = StrokeCap.Round, join = StrokeJoin.Round))
                    }
                }
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    for (c in inkColors) {
                        Box(
                            Modifier
                                .size(32.dp)
                                .clip(CircleShape)
                                .background(c)
                                .then(
                                    if (c == color) Modifier.border(3.dp, MaterialTheme.colorScheme.primary, CircleShape)
                                    else Modifier,
                                )
                                .clickable { color = c },
                        )
                    }
                }
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    listOf(3f to "Fine", 6f to "Pen", 14f to "Marker").forEach { (w, label) ->
                        FilterChip(selected = width == w, onClick = { width = w }, label = { Text(label) })
                    }
                }
            }
        }
    }
}

private fun InkStroke.toStyle() = Stroke(width, cap = StrokeCap.Round, join = StrokeJoin.Round)

private fun List<Offset>.toPath(): Path = Path().apply {
    if (isEmpty()) return@apply
    moveTo(first().x, first().y)
    if (size == 1) lineTo(first().x + 0.1f, first().y)
    for (i in 1 until size) {
        // Quadratic smoothing through midpoints.
        val prev = this@toPath[i - 1]
        val p = this@toPath[i]
        quadraticTo(prev.x, prev.y, (prev.x + p.x) / 2, (prev.y + p.y) / 2)
    }
    lineTo(last().x, last().y)
}

private fun render(strokes: List<InkStroke>, size: IntSize): Triple<ByteArray, Int, Int> {
    // Crop to the drawn content plus a margin so the note does not contain a mostly empty image.
    val margin = 32f
    val points = strokes.flatMap { it.points }
    val maxWidth = strokes.maxOf { it.width }
    val left = (points.minOf { it.x } - margin - maxWidth).coerceAtLeast(0f)
    val top = (points.minOf { it.y } - margin - maxWidth).coerceAtLeast(0f)
    val right = (points.maxOf { it.x } + margin + maxWidth).coerceAtMost(size.width.toFloat())
    val bottom = (points.maxOf { it.y } + margin + maxWidth).coerceAtMost(size.height.toFloat())
    val width = (right - left).toInt().coerceAtLeast(1)
    val height = (bottom - top).toInt().coerceAtLeast(1)

    val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    val canvas = android.graphics.Canvas(bitmap)
    canvas.drawColor(android.graphics.Color.WHITE)
    canvas.translate(-left, -top)
    val paint = android.graphics.Paint().apply {
        isAntiAlias = true
        style = android.graphics.Paint.Style.STROKE
        strokeCap = android.graphics.Paint.Cap.ROUND
        strokeJoin = android.graphics.Paint.Join.ROUND
    }
    for (stroke in strokes) {
        paint.color = stroke.color.toArgb()
        paint.strokeWidth = stroke.width
        canvas.drawPath(stroke.points.toPath().asAndroidPath(), paint)
    }
    val out = ByteArrayOutputStream()
    bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
    bitmap.recycle()
    return Triple(out.toByteArray(), width, height)
}
