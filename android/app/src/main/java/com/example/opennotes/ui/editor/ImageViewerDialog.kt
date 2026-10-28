package com.example.opennotes.ui.editor

import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.rememberTransformableState
import androidx.compose.foundation.gestures.transformable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Crop
import androidx.compose.material.icons.outlined.Draw
import androidx.compose.material.icons.outlined.SaveAlt
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import coil3.compose.AsyncImage

/**
 * Full screen images of a note: swipe between them, pinch to zoom (double tap toggles zoom; a
 * zoomed image pans instead of swiping). [images] are attachment ids, [loadModel] gives what
 * the image loader shows for one. [onSaveToGallery], [onCrop] and [onDraw] act on the image on
 * screen.
 */
@Composable
fun ImageViewerDialog(
    images: List<String>,
    initial: Int,
    loadModel: suspend (String) -> Any?,
    onDismiss: () -> Unit,
    onSaveToGallery: ((String) -> Unit)? = null,
    onCrop: ((String) -> Unit)? = null,
    onDraw: ((String) -> Unit)? = null,
) {
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val pager = rememberPagerState(initialPage = initial.coerceIn(0, (images.size - 1).coerceAtLeast(0))) { images.size }
        var zoomed by remember { mutableStateOf(false) }
        Box(
            Modifier
                .fillMaxSize()
                .background(Color.Black),
        ) {
            HorizontalPager(
                state = pager,
                // A zoomed image pans; swiping to the next one needs it at normal size.
                userScrollEnabled = !zoomed,
                key = { images[it] },
                modifier = Modifier.fillMaxSize(),
            ) { page ->
                ZoomableImage(
                    id = images[page],
                    loadModel = loadModel,
                    onZoomed = { if (page == pager.currentPage) zoomed = it },
                )
            }
            val current = images.getOrNull(pager.currentPage)
            IconButton(
                onClick = onDismiss,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .statusBarsPadding()
                    .padding(8.dp),
            ) { Icon(Icons.Filled.Close, "Close", tint = Color.White) }
            Row(
                Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(8.dp),
            ) {
                if (onCrop != null && current != null) {
                    IconButton(onClick = { onCrop(current) }) { Icon(Icons.Outlined.Crop, "Crop", tint = Color.White) }
                }
                if (onDraw != null && current != null) {
                    IconButton(onClick = { onDraw(current) }) { Icon(Icons.Outlined.Draw, "Draw on image", tint = Color.White) }
                }
                if (onSaveToGallery != null && current != null) {
                    IconButton(onClick = { onSaveToGallery(current) }) {
                        Icon(Icons.Outlined.SaveAlt, "Save to gallery", tint = Color.White)
                    }
                }
            }
            if (images.size > 1) {
                Text(
                    "${pager.currentPage + 1} / ${images.size}",
                    color = Color.White,
                    style = MaterialTheme.typography.labelLarge,
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .navigationBarsPadding()
                        .padding(16.dp)
                        .background(Color.Black.copy(alpha = 0.6f), RoundedCornerShape(50))
                        .padding(horizontal = 12.dp, vertical = 4.dp),
                )
            }
        }
    }
}

/** One page: the image fitted to the screen, pinch to zoom, double tap toggles zoom. */
@Composable
private fun ZoomableImage(id: String, loadModel: suspend (String) -> Any?, onZoomed: (Boolean) -> Unit) {
    val model by produceState<Any?>(null, id) { value = loadModel(id) }
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    fun zoomTo(value: Float) {
        scale = value
        if (value == 1f) offset = Offset.Zero
        onZoomed(value > 1f)
    }
    val transform = rememberTransformableState { _: Offset, zoom: Float, pan: Offset, _: Float ->
        zoomTo((scale * zoom).coerceIn(1f, 6f))
        if (scale > 1f) offset += pan
    }
    AsyncImage(
        model = model,
        contentDescription = null,
        contentScale = ContentScale.Fit,
        modifier = Modifier
            .fillMaxSize()
            .pointerInput(Unit) {
                detectTapGestures(onDoubleTap = { zoomTo(if (scale > 1f) 1f else 2.5f) })
            }
            // At normal size one finger swipes the pager; pinching always zooms.
            .transformable(transform, canPan = { scale > 1f })
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
                translationX = offset.x
                translationY = offset.y
            },
    )
}
