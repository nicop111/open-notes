package com.example.opennotes.core.model

import kotlinx.serialization.KSerializer
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.descriptors.buildClassSerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.JsonDecoder
import kotlinx.serialization.json.JsonEncoder
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/**
 * Polymorphic serializer for [Block] using a `"type"` discriminator.
 * Unknown types are preserved as [UnknownBlock] instead of failing.
 */
object BlockSerializer : KSerializer<Block> {
    private const val TYPE = "type"

    override val descriptor: SerialDescriptor = buildClassSerialDescriptor("opennotes.Block")

    override fun serialize(encoder: Encoder, value: Block) {
        val json = (encoder as? JsonEncoder)?.json
            ?: error("Blocks can only be serialized to JSON")
        val (type, element) = when (value) {
            is TextBlock -> "text" to json.encodeToJsonElement(TextBlock.serializer(), value)
            is TableBlock -> "table" to json.encodeToJsonElement(TableBlock.serializer(), value)
            is AttachmentBlock -> "attachment" to json.encodeToJsonElement(AttachmentBlock.serializer(), value)
            is DividerBlock -> "divider" to json.encodeToJsonElement(DividerBlock.serializer(), value)
            is UnknownBlock -> {
                encoder.encodeJsonElement(value.raw)
                return
            }
        }
        encoder.encodeJsonElement(JsonObject(mapOf(TYPE to JsonPrimitive(type)) + element.jsonObject))
    }

    override fun deserialize(decoder: Decoder): Block {
        val input = decoder as? JsonDecoder ?: error("Blocks can only be deserialized from JSON")
        val obj = input.decodeJsonElement().jsonObject
        val type = obj[TYPE]?.jsonPrimitive?.contentOrNull
        val body = JsonObject(obj - TYPE)
        val json = input.json
        return when (type) {
            "text" -> json.decodeFromJsonElement(TextBlock.serializer(), body)
            "table" -> json.decodeFromJsonElement(TableBlock.serializer(), body)
            "attachment" -> json.decodeFromJsonElement(AttachmentBlock.serializer(), body)
            "divider" -> json.decodeFromJsonElement(DividerBlock.serializer(), body)
            else -> UnknownBlock(
                id = obj["id"]?.jsonPrimitive?.contentOrNull ?: newId(),
                type = type ?: "unknown",
                raw = obj,
            )
        }
    }
}
