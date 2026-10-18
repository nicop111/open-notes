package com.example.opennotes.data.crypto

import com.example.opennotes.core.model.NoteDocument
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotEquals

class NoteCryptoTest {
    private val crypto = NoteCrypto(iterations = 1_000)
    private val doc = NoteDocument.fromPlainText("Secret\nThe vault code is 1234")

    @Test
    fun roundTrip() {
        val locked = crypto.encrypt(doc, "hunter2")
        assertEquals("Secret", locked.title)
        assertEquals(doc, crypto.decrypt(locked, "hunter2"))
    }

    @Test
    fun wrongPasswordFails() {
        val locked = crypto.encrypt(doc, "hunter2")
        assertFailsWith<WrongPasswordException> { NoteCrypto(1_000).decrypt(locked, "nope") }
    }

    @Test
    fun reEncryptionKeepsSaltButUsesFreshNonce() {
        val first = crypto.encrypt(doc, "pw")
        val second = crypto.encrypt(doc, "pw", reuseSaltFrom = first)
        assertEquals(first.salt, second.salt)
        assertNotEquals(first.nonce, second.nonce)
        assertEquals(doc, crypto.decrypt(second, "pw"))
    }

    @Test
    fun attachmentBytesRoundTrip() {
        val locked = crypto.encrypt(doc, "pw")
        val data = ByteArray(1000) { it.toByte() }
        val encrypted = crypto.encryptBytes(data, "pw", locked)
        assertEquals(1000 + 12 + 16, encrypted.size)
        kotlin.test.assertContentEquals(data, crypto.decryptBytes(encrypted, "pw", locked))
        assertFailsWith<WrongPasswordException> { NoteCrypto(1_000).decryptBytes(encrypted, "nope", locked) }
    }
}
