package com.example.opennotes.data.repo

import android.content.ContentValues
import android.content.Context
import android.os.Environment
import android.provider.MediaStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * Copies images into the phone's gallery (Pictures/Open Notes) via MediaStore.
 * Inserting our own images needs no storage permission on Android 10+.
 */
object GallerySaver {
    const val ALBUM = "Open Notes"

    suspend fun saveImage(context: Context, bytes: ByteArray, mimeType: String, displayName: String): Boolean =
        withContext(Dispatchers.IO) {
            val resolver = context.contentResolver
            val values = ContentValues().apply {
                put(MediaStore.Images.Media.DISPLAY_NAME, displayName)
                put(MediaStore.Images.Media.MIME_TYPE, mimeType)
                put(MediaStore.Images.Media.RELATIVE_PATH, "${Environment.DIRECTORY_PICTURES}/$ALBUM")
                put(MediaStore.Images.Media.IS_PENDING, 1)
            }
            val uri = resolver.insert(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), values)
                ?: return@withContext false
            runCatching {
                resolver.openOutputStream(uri)?.use { it.write(bytes) } ?: error("Cannot write")
                resolver.update(uri, ContentValues().apply { put(MediaStore.Images.Media.IS_PENDING, 0) }, null, null)
            }.onFailure { resolver.delete(uri, null, null) }.isSuccess
        }
}
