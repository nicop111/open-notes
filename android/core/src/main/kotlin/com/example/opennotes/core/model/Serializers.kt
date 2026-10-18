package com.example.opennotes.core.model

import kotlinx.serialization.KSerializer
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.descriptors.PrimitiveKind
import kotlinx.serialization.descriptors.PrimitiveSerialDescriptor
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder

/** Serializes an enum by a stable wire name and maps unknown names to a fallback value. */
abstract class WireNameEnumSerializer<E : Enum<E>>(
    serialName: String,
    private val values: Array<E>,
    private val wireName: (E) -> String,
    private val fallback: E,
) : KSerializer<E> {
    override val descriptor: SerialDescriptor = PrimitiveSerialDescriptor(serialName, PrimitiveKind.STRING)

    override fun serialize(encoder: Encoder, value: E) = encoder.encodeString(wireName(value))

    override fun deserialize(decoder: Decoder): E {
        val name = decoder.decodeString()
        return values.firstOrNull { wireName(it) == name } ?: fallback
    }
}

object MarkSerializer : WireNameEnumSerializer<Mark>(
    "opennotes.Mark", Mark.entries.toTypedArray(), Mark::wireName, Mark.Unknown,
)

object BlockStyleSerializer : WireNameEnumSerializer<BlockStyle>(
    "opennotes.BlockStyle", BlockStyle.entries.toTypedArray(), BlockStyle::wireName, BlockStyle.Body,
)

/** Span lists drop spans of unknown types when read, as FORMAT.md requires. */
object KnownSpansSerializer : KSerializer<List<Span>> {
    private val delegate = ListSerializer(Span.serializer())
    override val descriptor: SerialDescriptor = delegate.descriptor
    override fun serialize(encoder: Encoder, value: List<Span>) = delegate.serialize(encoder, value)
    override fun deserialize(decoder: Decoder): List<Span> = delegate.deserialize(decoder).filter { it.mark != Mark.Unknown }
}
