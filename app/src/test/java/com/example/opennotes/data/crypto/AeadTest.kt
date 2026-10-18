package com.example.opennotes.data.crypto

import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotEquals

class AeadTest {
    @Test
    fun roundTripAndTamperDetection() {
        val key = Aead.randomBytes(32)
        val data = "secret note".toByteArray()
        val blob = Aead.encrypt(key, data)
        assertContentEquals(data, Aead.decrypt(key, blob))
        assertNotEquals(blob.toList(), Aead.encrypt(key, data).toList()) // fresh nonce every time
        blob[blob.size - 1] = (blob.last() + 1).toByte()
        assertFailsWith<WrongPasswordException> { Aead.decrypt(key, blob) }
        assertFailsWith<WrongPasswordException> { Aead.decrypt(Aead.randomBytes(32), Aead.encrypt(key, data)) }
    }

    @Test
    fun passwordDerivedKeysAreStable() {
        val salt = Aead.randomBytes(16)
        assertContentEquals(Aead.deriveKey("pw", salt, 1000), Aead.deriveKey("pw", salt, 1000))
        assertNotEquals(Aead.deriveKey("pw", salt, 1000).toList(), Aead.deriveKey("pw2", salt, 1000).toList())
    }
}
