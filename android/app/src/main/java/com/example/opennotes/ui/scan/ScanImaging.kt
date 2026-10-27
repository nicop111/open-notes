package com.example.opennotes.ui.scan

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ColorMatrix
import android.graphics.ColorMatrixColorFilter
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.PointF
import android.media.ExifInterface
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.roundToInt

/** Look of a scanned page. */
enum class ScanFilter(val label: String) {
    Color("Color"),
    Grayscale("Grayscale"),
    Document("Document"),
}

/**
 * Image processing for the built-in document scanner, using only the Android framework
 * (no Google Play services, no native libraries).
 */
object ScanImaging {

    /** Decodes a camera photo, downsampled to at most [maxDimension] and rotated upright per its EXIF data. */
    fun loadOriented(file: File, maxDimension: Int = 2400): Bitmap {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(file.path, bounds)
        var sample = 1
        while (max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= maxDimension) sample *= 2
        val bitmap = BitmapFactory.decodeFile(file.path, BitmapFactory.Options().apply { inSampleSize = sample })
            ?: error("Could not read the photo")
        val degrees = when (ExifInterface(file.path).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)) {
            ExifInterface.ORIENTATION_ROTATE_90 -> 90
            ExifInterface.ORIENTATION_ROTATE_180 -> 180
            ExifInterface.ORIENTATION_ROTATE_270 -> 270
            else -> 0
        }
        return if (degrees == 0) bitmap else rotate(bitmap, degrees)
    }

    /** EXIF orientation of encoded image [bytes] (an `ExifInterface.ORIENTATION_*` value). */
    fun orientation(bytes: ByteArray): Int = runCatching {
        ExifInterface(ByteArrayInputStream(bytes)).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
    }.getOrDefault(ExifInterface.ORIENTATION_NORMAL)

    /** Size of the image in [bytes] as shown, i.e. with its EXIF orientation applied. */
    fun uprightSize(bytes: ByteArray): Pair<Int, Int>? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0) return null
        return if (turnsQuarter(orientation(bytes))) bounds.outHeight to bounds.outWidth else bounds.outWidth to bounds.outHeight
    }

    /**
     * Decodes image [bytes] upright (EXIF orientation applied), downsampled by powers of two
     * while the longer side stays at least [maxDimension] (`null`: full size).
     */
    fun decodeUpright(bytes: ByteArray, maxDimension: Int? = null): Bitmap {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        if (maxDimension != null) {
            while (max(bounds.outWidth, bounds.outHeight) / (sample * 2) >= maxDimension) sample *= 2
        }
        val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
            ?: error("Could not read the image")
        val matrix = orientationMatrix(orientation(bytes)) ?: return bitmap
        return Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
    }

    private fun turnsQuarter(orientation: Int) = orientation in listOf(
        ExifInterface.ORIENTATION_TRANSPOSE,
        ExifInterface.ORIENTATION_ROTATE_90,
        ExifInterface.ORIENTATION_TRANSVERSE,
        ExifInterface.ORIENTATION_ROTATE_270,
    )

    private fun orientationMatrix(orientation: Int): Matrix? = when (orientation) {
        ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> Matrix().apply { setScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_180 -> Matrix().apply { setRotate(180f) }
        ExifInterface.ORIENTATION_FLIP_VERTICAL -> Matrix().apply { setScale(1f, -1f) }
        ExifInterface.ORIENTATION_TRANSPOSE -> Matrix().apply { setRotate(90f); postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_90 -> Matrix().apply { setRotate(90f) }
        ExifInterface.ORIENTATION_TRANSVERSE -> Matrix().apply { setRotate(-90f); postScale(-1f, 1f) }
        ExifInterface.ORIENTATION_ROTATE_270 -> Matrix().apply { setRotate(-90f) }
        else -> null
    }

    /**
     * Cuts the quadrilateral [corners] (top left, top right, bottom right, bottom left, in
     * [source] pixels) out of [source] onto an upright [width] × [height] rectangle – the
     * perspective map of FORMAT.md, "Cropping images" (size from the core's `cropOutputSize`).
     */
    fun crop(source: Bitmap, corners: List<PointF>, width: Int, height: Int): Bitmap {
        val src = corners.flatMap { listOf(it.x, it.y) }.toFloatArray()
        val dst = floatArrayOf(0f, 0f, width.toFloat(), 0f, width.toFloat(), height.toFloat(), 0f, height.toFloat())
        val matrix = Matrix()
        check(matrix.setPolyToPoly(src, 0, dst, 0, 4)) { "Invalid crop outline" }
        val out = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        Canvas(out).drawBitmap(source, matrix, Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG))
        return out
    }

    fun toPng(bitmap: Bitmap): ByteArray =
        ByteArrayOutputStream().use { out ->
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, out)
            out.toByteArray()
        }

    fun rotate(bitmap: Bitmap, degrees: Int): Bitmap {
        val matrix = Matrix().apply { postRotate(degrees.toFloat()) }
        return Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, matrix, true)
    }

    /** Default page outline: the image inset by [inset] on every side (top-left, top-right, bottom-right, bottom-left). */
    fun defaultCorners(width: Int, height: Int, inset: Float = 0.06f): List<PointF> {
        val dx = width * inset
        val dy = height * inset
        return listOf(
            PointF(dx, dy),
            PointF(width - dx, dy),
            PointF(width - dx, height - dy),
            PointF(dx, height - dy),
        )
    }

    /** Size of the straightened page: the longer of each pair of opposite edges. */
    fun outputSize(corners: List<PointF>): Pair<Int, Int> {
        val (tl, tr, br, bl) = corners
        val width = max(hypot(tr.x - tl.x, tr.y - tl.y), hypot(br.x - bl.x, br.y - bl.y))
        val height = max(hypot(bl.x - tl.x, bl.y - tl.y), hypot(br.x - tr.x, br.y - tr.y))
        return width.roundToInt().coerceAtLeast(1) to height.roundToInt().coerceAtLeast(1)
    }

    /** Maps the quadrilateral [corners] of [source] onto an upright rectangle (perspective correction). */
    fun straighten(source: Bitmap, corners: List<PointF>): Bitmap {
        val (width, height) = outputSize(corners)
        val src = corners.flatMap { listOf(it.x, it.y) }.toFloatArray()
        val dst = floatArrayOf(0f, 0f, width.toFloat(), 0f, width.toFloat(), height.toFloat(), 0f, height.toFloat())
        val matrix = Matrix()
        check(matrix.setPolyToPoly(src, 0, dst, 0, 4)) { "Invalid page outline" }
        val out = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        Canvas(out).drawBitmap(source, matrix, Paint(Paint.FILTER_BITMAP_FLAG or Paint.ANTI_ALIAS_FLAG))
        return out
    }

    fun applyFilter(bitmap: Bitmap, filter: ScanFilter): Bitmap {
        if (filter == ScanFilter.Color) return bitmap
        val matrix = ColorMatrix().apply { setSaturation(0f) }
        if (filter == ScanFilter.Document) {
            // Strong contrast and a little extra brightness: paper turns white, ink dark.
            val contrast = 1.8f
            val translate = (-0.5f * contrast + 0.5f) * 255f + 25f
            matrix.postConcat(
                ColorMatrix(
                    floatArrayOf(
                        contrast, 0f, 0f, 0f, translate,
                        0f, contrast, 0f, 0f, translate,
                        0f, 0f, contrast, 0f, translate,
                        0f, 0f, 0f, 1f, 0f,
                    ),
                ),
            )
        }
        val out = Bitmap.createBitmap(bitmap.width, bitmap.height, Bitmap.Config.ARGB_8888)
        Canvas(out).drawBitmap(bitmap, 0f, 0f, Paint().apply { colorFilter = ColorMatrixColorFilter(matrix) })
        return out
    }

    fun toJpeg(bitmap: Bitmap, quality: Int = 88): ByteArray =
        ByteArrayOutputStream().use { out ->
            bitmap.compress(Bitmap.CompressFormat.JPEG, quality, out)
            out.toByteArray()
        }
}
