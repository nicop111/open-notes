package com.example.opennotes.core.model

import com.example.opennotes.ffi.decodeLockedContent
import com.example.opennotes.ffi.encodeLockedContent

/**
 * Encrypted body of a legacy locked note. See spec/CRYPTO.md ("Legacy: locked notes") for the
 * scheme: the UTF-8 JSON of the [NoteDocument] encrypted with AES-256-GCM using a key derived
 * from the note's password with PBKDF2-HMAC-SHA256. Binary values are standard Base64.
 */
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
    fun toJson(): String = encodeLockedContent(toFfi())

    companion object {
        const val KDF_PBKDF2_SHA256 = "pbkdf2-sha256"
        const val CIPHER_AES_256_GCM = "aes-256-gcm"

        fun fromJson(json: String): LockedContent = decodeLockedContent(json).toModel()
    }
}
