package com.example.opennotes.ui.scan

import android.graphics.Bitmap
import android.graphics.PointF
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.systemGestureExclusion
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.dp
import kotlin.math.min

/** Where the fitted photo lies inside an area of the given size. */
internal class Fit(areaWidth: Float, areaHeight: Float, photo: Bitmap, insetX: Float = 0f, insetY: Float = 0f) {
    val scale = min((areaWidth - 2 * insetX) / photo.width, (areaHeight - 2 * insetY) / photo.height)
    private val left = (areaWidth - photo.width * scale) / 2f
    private val top = (areaHeight - photo.height * scale) / 2f
    fun toScreen(p: PointF) = Offset(left + p.x * scale, top + p.y * scale)
}

/**
 * Shows the photo with a draggable quadrilateral (top left, top right, bottom right, bottom
 * left, in [photo] pixels). With [rectangle], dragging a corner moves its neighbours too, so
 * the outline stays an upright rectangle; [isValid] can reject an outline (e.g. a twisted one).
 */
@Composable
fun CornerEditor(
    photo: Bitmap,
    corners: MutableList<PointF>,
    rectangle: Boolean = false,
    isValid: (List<PointF>) -> Boolean = { true },
    dim: Boolean = false,
) {
    val keepRectangle by rememberUpdatedState(rectangle)
    val handleRadius = with(LocalDensity.current) { 14.dp.toPx() }
    val touchRadius = with(LocalDensity.current) { 48.dp.toPx() }
    val accent = MaterialTheme.colorScheme.primary
    val image = remember(photo) { photo.asImageBitmap() }
    var dragging by remember { mutableStateOf(-1) }

    // Read here so the gesture exclusions below follow the handles.
    val handles = corners.toList()
    // The photo keeps a margin so handles on its edges stay whole and touchable; the canvas
    // (and its touch area) covers the margin too.
    val insetX = with(LocalDensity.current) { 32.dp.toPx() }
    val insetY = with(LocalDensity.current) { 16.dp.toPx() }
    Box(Modifier.fillMaxSize()) {
        Image(
            image,
            contentDescription = "Photo",
            contentScale = ContentScale.Fit,
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 32.dp, vertical = 16.dp),
        )
        Canvas(
            Modifier
                .fillMaxSize()
                .then(
                    // A handle near a screen edge must not start the back gesture (the system
                    // honours only small exclusions, so one square per handle).
                    handles.fold(Modifier as Modifier) { modifier, corner ->
                        modifier.systemGestureExclusion { coordinates ->
                            val center = Fit(coordinates.size.width.toFloat(), coordinates.size.height.toFloat(), photo, insetX, insetY).toScreen(corner)
                            Rect(center.x - touchRadius, center.y - touchRadius, center.x + touchRadius, center.y + touchRadius)
                        }
                    },
                )
                .pointerInput(photo, insetX, insetY) {
                    // Mapping is derived from this node's own size, so it always matches the drawing.
                    fun fit() = Fit(size.width.toFloat(), size.height.toFloat(), photo, insetX, insetY)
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
                                val moved = PointF(
                                    (p.x + delta.x / scale).coerceIn(0f, photo.width.toFloat()),
                                    (p.y + delta.y / scale).coerceIn(0f, photo.height.toFloat()),
                                )
                                val next = corners.toMutableList()
                                next[dragging] = moved
                                if (keepRectangle) {
                                    // TL-TR and BL-BR share a row, TL-BL and TR-BR a column.
                                    val (row, column) = when (dragging) {
                                        0 -> 1 to 3
                                        1 -> 0 to 2
                                        2 -> 3 to 1
                                        else -> 2 to 0
                                    }
                                    next[row] = PointF(next[row].x, moved.y)
                                    next[column] = PointF(moved.x, next[column].y)
                                }
                                if (isValid(next)) next.forEachIndexed { i, point -> corners[i] = point }
                            }
                        },
                    )
                },
        ) {
            if (corners.size != 4) return@Canvas
            val fit = Fit(size.width, size.height, photo, insetX, insetY)
            val points = corners.map(fit::toScreen)
            val outline = Path().apply {
                moveTo(points[0].x, points[0].y)
                for (i in 1..3) lineTo(points[i].x, points[i].y)
                close()
            }
            if (dim) {
                // Darken what is cut away.
                val cut = Path().apply {
                    fillType = androidx.compose.ui.graphics.PathFillType.EvenOdd
                    addRect(Rect(fit.toScreen(PointF(0f, 0f)), fit.toScreen(PointF(photo.width.toFloat(), photo.height.toFloat()))))
                    addPath(outline)
                }
                drawPath(cut, Color.Black.copy(alpha = 0.55f))
            } else {
                drawPath(outline, accent.copy(alpha = 0.18f))
            }
            drawPath(outline, accent, style = Stroke(width = 3.dp.toPx()))
            points.forEachIndexed { i, point ->
                drawCircle(Color.White, radius = handleRadius, center = point)
                drawCircle(accent, radius = handleRadius * if (i == dragging) 0.8f else 0.6f, center = point)
            }
        }
    }
}
