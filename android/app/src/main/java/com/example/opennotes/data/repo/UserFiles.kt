package com.example.opennotes.data.repo

import android.content.Context
import android.graphics.BitmapFactory
import android.net.Uri
import android.provider.OpenableColumns
import android.webkit.MimeTypeMap
import com.example.opennotes.ffi.maxFileBytes
import com.example.opennotes.ui.scan.ScanImaging

/** A file over 100 MB (spec/FORMAT.md, "Files"; decision 0018). */
class FileTooLargeException(name: String) : Exception("$name is too large – files can have at most 100 MB")

/** A file the user picked or shared, read into memory. */
class UserFile(
    val bytes: ByteArray,
    val mimeType: String,
    val fileName: String,
    /** Upright size of images (EXIF turns applied). */
    val width: Int?,
    val height: Int?,
)

/**
 * Reads the content behind [uri] with its name, type and (images) size. Files over 100 MB are
 * refused with [FileTooLargeException] – by the size the provider reports before reading, and
 * while reading for providers that don't report one.
 */
fun readUserFile(context: Context, uri: Uri): UserFile {
    val resolver = context.contentResolver
    val max = maxFileBytes().toLong()
    var name: String? = null
    var size: Long? = null
    runCatching {
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                c.getColumnIndex(OpenableColumns.DISPLAY_NAME).takeIf { it >= 0 && !c.isNull(it) }?.let { name = c.getString(it) }
                c.getColumnIndex(OpenableColumns.SIZE).takeIf { it >= 0 && !c.isNull(it) }?.let { size = c.getLong(it) }
            }
        }
    }
    val fallbackName = name ?: uri.lastPathSegment?.substringAfterLast('/') ?: "file"
    if ((size ?: 0) > max) throw FileTooLargeException(fallbackName)
    val bytes = requireNotNull(resolver.openInputStream(uri)) { "Cannot open $uri" }.use { input ->
        val buffer = java.io.ByteArrayOutputStream()
        val chunk = ByteArray(64 * 1024)
        var total = 0L
        while (true) {
            val n = input.read(chunk)
            if (n < 0) break
            total += n
            if (total > max) throw FileTooLargeException(fallbackName)
            buffer.write(chunk, 0, n)
        }
        buffer.toByteArray()
    }
    var mimeType = resolver.getType(uri)
        ?: MimeTypeMap.getSingleton().getMimeTypeFromExtension(fallbackName.substringAfterLast('.', "").lowercase())
        ?: "application/octet-stream"
    var width: Int? = null
    var height: Int? = null
    if (mimeType.startsWith("image/") || mimeType == "application/octet-stream") {
        // Also sniffs images whose type the source did not report (e.g. file:// URIs).
        val options = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
        if (options.outWidth > 0) {
            // The size as shown: camera photos are often stored sideways with an EXIF turn.
            ScanImaging.uprightSize(bytes)?.let { (w, h) ->
                width = w
                height = h
            }
            options.outMimeType?.let { mimeType = it }
        }
    }
    val extension = MimeTypeMap.getSingleton().getExtensionFromMimeType(mimeType)
    val fileName = if (extension != null && !fallbackName.contains('.')) "$fallbackName.$extension" else fallbackName
    return UserFile(bytes, mimeType, fileName, width, height)
}
