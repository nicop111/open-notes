package com.example.opennotes.ui.common

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import coil3.compose.AsyncImage
import com.example.opennotes.OpenNotesApp

/** Shows an image attachment; attachments are stored encrypted, so the bytes are decrypted first. */
@Composable
fun AttachmentImage(
    attachmentId: String,
    modifier: Modifier = Modifier,
    contentScale: ContentScale = ContentScale.Crop,
    contentDescription: String? = null,
) {
    val app = LocalContext.current.applicationContext as OpenNotesApp
    // Shown as soon as the bytes are here (a synced note can arrive before its images).
    val model by produceState<Any?>(null, attachmentId) {
        runCatching { app.container.attachments.imageModels(attachmentId).collect { value = it } }
    }
    AsyncImage(model = model, contentDescription = contentDescription, contentScale = contentScale, modifier = modifier)
}
