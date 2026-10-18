package com.example.opennotes.data.crypto

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.io.File
import java.util.Base64
import javax.crypto.Cipher
import kotlin.test.Test
import kotlin.test.assertContentEquals

/** Runs the shared crypto fixtures in `spec/test-vectors/crypto`. */
class CryptoVectorsTest {
    private val dir = File(checkNotNull(System.getProperty("openNotes.testVectors")) { "openNotes.testVectors not set" }, "crypto")

    private fun cases(name: String): List<JsonObject> =
        Json.parseToJsonElement(File(dir, name).readText()).jsonObject.getValue("cases").jsonArray.map { it.jsonObject }

    private fun JsonObject.hex(key: String): ByteArray = getValue(key).jsonPrimitive.content.chunked(2).map { it.toInt(16).toByte() }.toByteArray()

    @Test
    fun aesGcm() {
        for (case in cases("aes-gcm.json")) {
            val key = case.hex("key")
            val nonce = case.hex("nonce")
            val blob = case.hex("blob")
            assertContentEquals(nonce + Aead.cipher(Cipher.ENCRYPT_MODE, key, nonce).doFinal(case.hex("plaintext")), blob, case.toString())
            assertContentEquals(case.hex("plaintext"), Aead.decrypt(key, blob), case.toString())
        }
    }

    @Test
    fun passwordWrappedKey() {
        val json = Json { ignoreUnknownKeys = true }
        for (case in cases("password-wrap.json")) {
            val wrapped = json.decodeFromJsonElement(PasswordWrappedKey.serializer(), case.getValue("key"))
            val password = case.getValue("password").jsonPrimitive.content
            val derived = Aead.deriveKey(password, Base64.getDecoder().decode(wrapped.salt), wrapped.iterations)
            assertContentEquals(case.hex("derivedKey"), derived, case.toString())
            assertContentEquals(case.hex("dataKey"), Aead.decrypt(derived, Base64.getDecoder().decode(wrapped.wrappedKey)), case.toString())
        }
    }
}
