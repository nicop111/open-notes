package com.example.opennotes.core

import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.TextBlock
import com.example.opennotes.core.text.LineDisplay
import com.example.opennotes.core.text.lineDisplay
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

/** Runs `spec/test-vectors/display/lines.json` through the Kotlin [lineDisplay]. */
class LineDisplayVectorsTest {
    private val file = File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "display/lines.json")

    @Test
    fun lines() {
        val cases = Json.parseToJsonElement(file.readText()).jsonObject.getValue("cases").jsonArray
        for (case in cases.map { it.jsonObject }) {
            val name = case.getValue("name").jsonPrimitive.content
            // Read the block through the codec so styles and spans are read exactly as in documents.
            val block = NoteCodec.decode("""{"version":1,"blocks":[${case.getValue("block")}]}""").blocks.single() as TextBlock
            val expected = when (val e = case.getValue("expected").jsonPrimitive.content) {
                "normal" -> LineDisplay.Normal
                "code" -> LineDisplay.Code
                "formula" -> LineDisplay.Formula
                else -> error("unknown expectation $e")
            }
            assertEquals(expected, lineDisplay(block.style, block.content), name)
        }
    }
}
