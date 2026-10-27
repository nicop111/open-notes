package com.example.opennotes.ui.editor

import android.graphics.Bitmap
import android.graphics.PointF
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.example.opennotes.ffi.cropCornersValid
import com.example.opennotes.ui.scan.CornerEditor
import com.example.opennotes.ui.scan.ScanImaging
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlin.math.max
import kotlin.math.roundToLong

/** Longer side the crop screen shows the original at. */
private const val PREVIEW_SIDE = 2048

/**
 * Crops an image (FORMAT.md, "Cropped images"): the original with four corner handles. As a
 * rectangle the outline stays upright; in perspective every corner moves freely, like a scan of
 * a page photographed at an angle. [onApply] gets the corners in pixels of the upright original
 * (x, y of top left, top right, bottom right, bottom left), or `null` to remove the crop.
 */
@Composable
fun ImageCropDialog(
    loadOriginal: suspend () -> ByteArray?,
    corners: List<Long>?,
    onApply: (List<Long>?) -> Unit,
    onDismiss: () -> Unit,
) {
    // The preview bitmap and how many original pixels one of its pixels covers.
    var preview by remember { mutableStateOf<Pair<Bitmap, Float>?>(null) }
    var natural by remember { mutableStateOf(0L to 0L) }
    var failed by remember { mutableStateOf(false) }
    val outline = remember { mutableStateListOf<PointF>() }
    var rectangle by remember { mutableStateOf(true) }
    LaunchedEffect(Unit) {
        val loaded = withContext(Dispatchers.Default) {
            runCatching {
                val bytes = checkNotNull(loadOriginal())
                val (width, height) = checkNotNull(ScanImaging.uprightSize(bytes))
                val bitmap = ScanImaging.decodeUpright(bytes, PREVIEW_SIDE)
                natural = width.toLong() to height.toLong()
                bitmap to max(width, height).toFloat() / max(bitmap.width, bitmap.height)
            }.getOrNull()
        }
        if (loaded == null) {
            failed = true
            return@LaunchedEffect
        }
        val (bitmap, factor) = loaded
        val start = corners?.chunked(2)?.map { (x, y) -> PointF(x / factor, y / factor) } ?: fullOutline(bitmap)
        outline.addAll(start)
        rectangle = start[0].y == start[1].y && start[3].y == start[2].y && start[0].x == start[3].x && start[1].x == start[2].x
        preview = loaded
    }

    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(
            Modifier
                .fillMaxSize()
                .background(Color.Black)
                .statusBarsPadding()
                .navigationBarsPadding(),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Cancel", tint = Color.White) }
                Text("Crop", color = Color.White, modifier = Modifier.weight(1f))
                if (corners != null) {
                    TextButton(onClick = { onApply(null) }) { Text("Remove crop") }
                }
            }
            Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                val current = preview
                when {
                    failed -> Text("The image could not be read", color = Color.White)
                    current == null -> CircularProgressIndicator()
                    else -> CornerEditor(
                        photo = current.first,
                        corners = outline,
                        rectangle = rectangle,
                        isValid = { cropCornersValid(toOriginal(it, current.second, natural)) },
                        dim = true,
                    )
                }
            }
            SingleChoiceSegmentedButtonRow(
                Modifier
                    .align(Alignment.CenterHorizontally)
                    .padding(top = 8.dp),
            ) {
                listOf(true to "Rectangle", false to "Perspective").forEachIndexed { i, (isRectangle, label) ->
                    SegmentedButton(
                        selected = rectangle == isRectangle,
                        onClick = {
                            rectangle = isRectangle
                            if (isRectangle && outline.size == 4) {
                                // Back to a rectangle: the bounding box of the outline.
                                val left = minOf(outline[0].x, outline[3].x)
                                val right = maxOf(outline[1].x, outline[2].x)
                                val top = minOf(outline[0].y, outline[1].y)
                                val bottom = maxOf(outline[2].y, outline[3].y)
                                outline[0] = PointF(left, top)
                                outline[1] = PointF(right, top)
                                outline[2] = PointF(right, bottom)
                                outline[3] = PointF(left, bottom)
                            }
                        },
                        shape = SegmentedButtonDefaults.itemShape(i, 2),
                        // The screen is always dark.
                        colors = SegmentedButtonDefaults.colors(inactiveContainerColor = Color.Black, inactiveContentColor = Color.White),
                    ) { Text(label) }
                }
            }
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.End),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(
                    onClick = {
                        preview?.let { (bitmap, _) ->
                            fullOutline(bitmap).forEachIndexed { i, p -> outline[i] = p }
                            rectangle = true
                        }
                    },
                    enabled = preview != null,
                ) { Text("Whole image") }
                Button(
                    onClick = {
                        val (_, factor) = preview ?: return@Button
                        val result = toOriginal(outline, factor, natural)
                        val (w, h) = natural
                        val whole = listOf(0L, 0L, w, 0L, w, h, 0L, h)
                        if (cropCornersValid(result)) onApply(result.takeIf { it != whole })
                    },
                    enabled = preview != null,
                ) { Text("Apply") }
            }
        }
    }
}

private fun fullOutline(bitmap: Bitmap): List<PointF> {
    val (w, h) = bitmap.width.toFloat() to bitmap.height.toFloat()
    return listOf(PointF(0f, 0f), PointF(w, 0f), PointF(w, h), PointF(0f, h))
}

/** Preview corners → x, y pixel positions in the original (of [natural] size). */
private fun toOriginal(points: List<PointF>, factor: Float, natural: Pair<Long, Long>): List<Long> =
    points.flatMap {
        listOf(
            (it.x * factor).roundToLong().coerceIn(0, natural.first),
            (it.y * factor).roundToLong().coerceIn(0, natural.second),
        )
    }
