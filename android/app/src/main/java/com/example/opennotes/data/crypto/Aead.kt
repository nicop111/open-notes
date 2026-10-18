package com.example.opennotes.data.crypto

import com.example.opennotes.ffi.CoreException

/**
 * AES-256-GCM with a random 12 byte nonce, implemented by the shared Rust core (spec/CRYPTO.md).
 * Blob layout: nonce || ciphertext || 16 byte tag.
 */
object Aead {
    const val NONCE_BYTES = 12
    const val TAG_BITS = 128

    fun randomBytes(size: Int): ByteArray = com.example.opennotes.ffi.randomBytes(size.toUInt())

    fun encrypt(key: ByteArray, plaintext: ByteArray): ByteArray =
        com.example.opennotes.ffi.encrypt(key, plaintext, ByteArray(0))

    fun decrypt(key: ByteArray, blob: ByteArray): ByteArray = wrongPassword {
        com.example.opennotes.ffi.decrypt(key, blob, ByteArray(0))
    }

    /** PBKDF2-HMAC-SHA256 → 256 bit key. */
    fun deriveKey(password: String, salt: ByteArray, iterations: Int): ByteArray =
        com.example.opennotes.ffi.deriveKeyPbkdf2(password, salt, iterations.toUInt())
}

/** Runs [block], turning the core's authentication failure into [WrongPasswordException]. */
inline fun <T> wrongPassword(block: () -> T): T = try {
    block()
} catch (_: CoreException.WrongKeyOrCorrupted) {
    throw WrongPasswordException()
}
