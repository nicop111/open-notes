package com.example.opennotes.core

import com.example.opennotes.core.model.Block
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.text.ListMove
import com.example.opennotes.core.text.listItemMove
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

/** Runs `spec/test-vectors/editing/list-move.json` through the Kotlin [listItemMove]. */
class ListMoveVectorsTest {
    private val file = File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "editing/list-move.json")

    @Test
    fun listMoves() {
        val cases = Json.parseToJsonElement(file.readText()).jsonObject.getValue("cases").jsonArray
        for (case in cases.map { it.jsonObject }) {
            val name = case.getValue("name").jsonPrimitive.content
            // Build the blocks through the codec so styles are read exactly as in documents.
            val json = case.getValue("blocks").jsonArray.mapIndexed { i, b ->
                val (style, indent) = b.jsonArray
                """{"type":"text","id":"b$i","style":$style,"indent":$indent}"""
            }.joinToString(",", """{"version":1,"blocks":[""", "]}")
            val blocks: List<Block> = NoteCodec.decode(json).blocks
            for (query in case.getValue("queries").jsonArray.map { it.jsonObject }) {
                val index = query.getValue("index").jsonPrimitive.int
                val up = query.getValue("up").jsonPrimitive.boolean
                val expected = query.getValue("expected").takeIf { it != JsonNull }?.jsonObject?.let {
                    ListMove(it.getValue("start").jsonPrimitive.int, it.getValue("end").jsonPrimitive.int, it.getValue("to").jsonPrimitive.int)
                }
                assertEquals(expected, listItemMove(blocks, index, up), "$name: $index ${if (up) "up" else "down"}")
            }
        }
    }
}
