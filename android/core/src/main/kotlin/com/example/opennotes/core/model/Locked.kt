package com.example.opennotes.core.model

import kotlinx.serialization.Serializable

/**
 * Encrypted body of a locked note. See spec/CRYPTO.md ("Legacy: locked notes") for the exact scheme:
 * the UTF-8 JSON of the [NoteDocument] is encrypted with AES-256-GCM using a key derived from
 * the notes password with PBKDF2-HMAC-SHA256. Binary values are standard Base64.
 */
@Serializable
data class LockedContent(
    val version: Int = 1,
    val kdf: String = KDF_PBKDF2_SHA256,
    val iterations: Int,
    val salt: String,
    val cipher: String = CIPHER_AES_256_GCM,
    val nonce: String,
    val ciphertext: String,
    /** The title stays readable so locked notes can be listed (like Apple Notes). */
    val title: String,
) {
    companion object {
        const val KDF_PBKDF2_SHA256 = "pbkdf2-sha256"
        const val CIPHER_AES_256_GCM = "aes-256-gcm"
    }
}
