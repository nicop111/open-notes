package com.example.opennotes.core

import com.example.opennotes.core.text.Links
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import kotlin.test.Test
import kotlin.test.assertEquals

/** Runs `spec/test-vectors/links` (detected links, "Cleanup links") through [Links]. */
class LinkVectorsTest {
    private val dir = File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "links")

    private fun load(name: String): JsonObject = Json.parseToJsonElement(File(dir, name).readText()).jsonObject

    @Test
    fun detect() {
        for (case in load("detect.json").getValue("cases").jsonArray.map { it.jsonObject }) {
            val text = case.getValue("text").jsonPrimitive.content
            val expected = case.getValue("links").jsonArray.map { it.jsonObject }.map {
                Triple(it.getValue("start").jsonPrimitive.int, it.getValue("end").jsonPrimitive.int, it.getValue("url").jsonPrimitive.content)
            }
            assertEquals(expected, Links.find(text).map { Triple(it.start, it.end, it.url) }, text)
        }
    }

    @Test
    fun clean() {
        val vector = load("clean.json")
        for (case in vector.getValue("urls").jsonArray.map { it.jsonObject }) {
            val url = case.getValue("url").jsonPrimitive.content
            assertEquals(case.getValue("cleaned").jsonPrimitive.content, Links.clean(url), url)
        }
        for (case in vector.getValue("texts").jsonArray.map { it.jsonObject }) {
            val text = case.getValue("text").jsonPrimitive.content
            assertEquals(case.getValue("cleanedText").jsonPrimitive.content, Links.cleanText(text), text)
        }
    }
}
