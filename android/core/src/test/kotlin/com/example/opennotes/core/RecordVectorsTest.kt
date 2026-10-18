package com.example.opennotes.core

import com.example.opennotes.core.model.Attachment
import com.example.opennotes.core.model.BackupManifest
import com.example.opennotes.core.model.Folder
import com.example.opennotes.core.model.Note
import com.example.opennotes.core.model.NoteJson
import com.example.opennotes.core.model.SmartFolder
import kotlinx.serialization.KSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * Runs the shared record fixtures in `spec/test-vectors/records`: each input is decoded and
 * re-encoded. `./gradlew :core:test -PupdateVectors` rewrites the `expected` values.
 */
class RecordVectorsTest {
    private val dir = File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "records")
    private val update = System.getProperty("openNotes.updateVectors") == "true"
    private val pretty = Json { prettyPrint = true; prettyPrintIndent = "  " }

    private fun serializer(type: String): KSerializer<*> = when (type) {
        "folder" -> Folder.serializer()
        "note" -> Note.serializer()
        "attachment" -> Attachment.serializer()
        "smartFolder" -> SmartFolder.serializer()
        "manifest" -> BackupManifest.serializer()
        else -> error("unknown record type $type")
    }

    @Suppress("UNCHECKED_CAST")
    private fun roundTrip(serializer: KSerializer<*>, input: JsonElement): JsonElement {
        val s = serializer as KSerializer<Any>
        return NoteJson.encodeToJsonElement(s, NoteJson.decodeFromJsonElement(s, input))
    }

    @Test
    fun recordVectors() {
        val files = dir.listFiles { f -> f.extension == "json" }.orEmpty().sortedBy { it.name }
        assertTrue(files.isNotEmpty(), "no vectors in $dir")
        for (file in files) {
            val vector = Json.parseToJsonElement(file.readText()).jsonObject
            val serializer = serializer(vector.getValue("type").jsonPrimitive.content)
            val cases = vector.getValue("cases").jsonArray.map { it.jsonObject }
            if (update) {
                val updated = cases.map { JsonObject(it + ("expected" to JsonObject(mapOf("encoded" to roundTrip(serializer, it.getValue("input")))))) }
                file.writeText(pretty.encodeToString(JsonElement.serializer(), JsonObject(vector + ("cases" to JsonArray(updated)))) + "\n")
                continue
            }
            cases.forEachIndexed { i, case ->
                val expected = case.getValue("expected").jsonObject.getValue("encoded")
                assertEquals(expected, roundTrip(serializer, case.getValue("input")), "${file.name} case $i")
            }
        }
    }
}
