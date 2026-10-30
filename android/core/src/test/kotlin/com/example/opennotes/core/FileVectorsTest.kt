package com.example.opennotes.core

import com.example.opennotes.ffi.downloadsForPreview
import com.example.opennotes.ffi.isTextFile
import com.example.opennotes.ffi.maxFileBytes
import com.example.opennotes.ffi.textPreview
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

/** Runs `spec/test-vectors/files` (size limit, text previews; decision 0018) through the core. */
class FileVectorsTest {
    private val vector = Json.parseToJsonElement(
        File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "files/text.json").readText(),
    ).jsonObject

    @Test
    fun limit() {
        assertEquals(vector.getValue("maxFileBytes").jsonPrimitive.long, maxFileBytes().toLong())
    }

    @Test
    fun textFiles() {
        for (case in vector.getValue("types").jsonArray.map { it.jsonObject }) {
            val mime = case.getValue("mimeType").jsonPrimitive.content
            val name = case.getValue("fileName").jsonPrimitive.content
            assertEquals(case.getValue("isText").jsonPrimitive.boolean, isTextFile(mime, name), "$mime $name")
        }
    }

    @Test
    fun previewDownloads() {
        for (case in vector.getValue("previewDownloads").jsonArray.map { it.jsonObject }) {
            val mime = case.getValue("mimeType").jsonPrimitive.content
            val name = case.getValue("fileName").jsonPrimitive.content
            val size = case.getValue("byteSize").jsonPrimitive.long
            assertEquals(case.getValue("downloads").jsonPrimitive.boolean, downloadsForPreview(mime, name, size), "$name $size")
        }
    }

    @Test
    fun previews() {
        for (case in vector.getValue("contents").jsonArray.map { it.jsonObject }) {
            val hex = case.getValue("hex").jsonPrimitive.content
            val bytes = hex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
            assertEquals(case.getValue("text").jsonPrimitive.contentOrNull, textPreview(bytes)?.text, hex)
        }
    }
}
