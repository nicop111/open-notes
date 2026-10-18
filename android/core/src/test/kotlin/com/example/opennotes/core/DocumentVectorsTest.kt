package com.example.opennotes.core

import com.example.opennotes.core.export.MarkdownExporter
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.NoteJson
import com.example.opennotes.core.text.hiddenByCollapse
import com.example.opennotes.core.text.listNumbers
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

/**
 * Runs the shared document fixtures in `spec/test-vectors/document` (see its README).
 * `./gradlew :core:test -PupdateVectors` rewrites their `expected` part from this implementation.
 */
class DocumentVectorsTest {
    private val dir = File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "document")
    private val update = System.getProperty("openNotes.updateVectors") == "true"
    private val pretty = Json { prettyPrint = true; prettyPrintIndent = "  " }

    @Test
    fun documentVectors() {
        val files = dir.listFiles { f -> f.extension == "json" }.orEmpty().sortedBy { it.name }
        assertTrue(files.isNotEmpty(), "no vectors in $dir")
        for (file in files) {
            val vector = Json.parseToJsonElement(file.readText()).jsonObject
            val actual = evaluate(vector.getValue("input"))
            if (update) {
                file.writeText(pretty.encodeToString(JsonElement.serializer(), JsonObject(vector + ("expected" to actual))) + "\n")
                continue
            }
            val expected = vector["expected"]?.jsonObject ?: error("${file.name}: no expected values")
            for ((key, value) in expected) {
                assertEquals(value, actual[key], "${file.name}: $key")
            }
        }
    }

    private fun evaluate(input: JsonElement): JsonObject {
        val doc = NoteCodec.decode(input.toString())
        val (done, total) = doc.checklistProgress()
        return buildJsonObject {
            put("encoded", NoteJson.parseToJsonElement(NoteCodec.encode(doc)))
            put("title", JsonPrimitive(doc.title))
            put("plainText", JsonPrimitive(doc.plainText()))
            put("preview", JsonPrimitive(doc.previewText()))
            put("tags", JsonArray(doc.tags().sorted().map(::JsonPrimitive)))
            put("mentions", JsonArray(doc.mentions().sorted().map(::JsonPrimitive)))
            put("checklist", buildJsonObject { put("done", JsonPrimitive(done)); put("total", JsonPrimitive(total)) })
            put("numbering", JsonArray(listNumbers(doc.blocks).map { it?.let(::JsonPrimitive) ?: JsonNull }))
            put("hidden", JsonArray(hiddenByCollapse(doc.blocks).map(::JsonPrimitive)))
            put("markdown", JsonPrimitive(MarkdownExporter.export(doc)))
        }
    }
}
