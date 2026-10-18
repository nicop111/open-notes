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
    val model by produceState<Any?>(null, attachmentId) {
        value = runCatching { app.container.attachments.imageModel(attachmentId) }.getOrNull()
    }
    AsyncImage(model = model, contentDescription = contentDescription, contentScale = contentScale, modifier = modifier)
}
