package com.example.opennotes.data.crypto

import com.example.opennotes.core.model.LockedContent
import com.example.opennotes.core.model.NoteCodec
import com.example.opennotes.core.model.NoteDocument
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.PBEKeySpec
import javax.crypto.spec.SecretKeySpec

class WrongPasswordException : Exception("Wrong password")

/**
 * Legacy: the per-note lock of older versions, kept only to convert such notes
 * ([com.example.opennotes.data.repo.NotesRepository.convertLegacyLockedNotes]).
 *
 * Password based encryption of note documents (see [LockedContent]).
 * Uses only standard JCA algorithms so the scheme is reproducible on any platform
 * (WebCrypto, CryptoKit + CommonCrypto, …).
 */
class NoteCrypto(private val iterations: Int = DEFAULT_ITERATIONS) {
    private val random = SecureRandom()
    private val encoder = Base64.getEncoder()
    private val decoder = Base64.getDecoder()

    /** Derived keys per (password, salt); PBKDF2 is deliberately slow and notes autosave often. */
    private val keyCache = HashMap<Pair<String, String>, ByteArray>()

    fun encrypt(document: NoteDocument, password: String, reuseSaltFrom: LockedContent? = null): LockedContent {
        val salt = reuseSaltFrom?.salt?.let(decoder::decode) ?: ByteArray(SALT_BYTES).also(random::nextBytes)
        val rounds = reuseSaltFrom?.iterations ?: iterations
        val key = deriveKey(password, salt, rounds)
        val nonce = ByteArray(NONCE_BYTES).also(random::nextBytes)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(TAG_BITS, nonce))
        val ciphertext = cipher.doFinal(NoteCodec.encode(document).toByteArray(Charsets.UTF_8))
        return LockedContent(
            iterations = rounds,
            salt = encoder.encodeToString(salt),
            nonce = encoder.encodeToString(nonce),
            ciphertext = encoder.encodeToString(ciphertext),
            title = document.title,
        )
    }

    fun decrypt(locked: LockedContent, password: String): NoteDocument {
        require(locked.kdf == LockedContent.KDF_PBKDF2_SHA256 && locked.cipher == LockedContent.CIPHER_AES_256_GCM) {
            "Unsupported encryption ${locked.kdf}/${locked.cipher}"
        }
        val key = deriveKey(password, decoder.decode(locked.salt), locked.iterations)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(TAG_BITS, decoder.decode(locked.nonce)))
        val plaintext = try {
            cipher.doFinal(decoder.decode(locked.ciphertext))
        } catch (_: AEADBadTagException) {
            throw WrongPasswordException()
        }
        return NoteCodec.decode(plaintext.toString(Charsets.UTF_8))
    }

    /**
     * Encrypts attachment bytes with the key of a locked note ([params] supplies salt and
     * iterations). Output layout: 12 byte nonce || ciphertext || 16 byte tag.
     */
    fun encryptBytes(data: ByteArray, password: String, params: LockedContent): ByteArray {
        val key = deriveKey(password, decoder.decode(params.salt), params.iterations)
        val nonce = ByteArray(NONCE_BYTES).also(random::nextBytes)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(TAG_BITS, nonce))
        return nonce + cipher.doFinal(data)
    }

    fun decryptBytes(data: ByteArray, password: String, params: LockedContent): ByteArray {
        val key = deriveKey(password, decoder.decode(params.salt), params.iterations)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(TAG_BITS, data, 0, NONCE_BYTES))
        return try {
            cipher.doFinal(data, NONCE_BYTES, data.size - NONCE_BYTES)
        } catch (_: AEADBadTagException) {
            throw WrongPasswordException()
        }
    }

    /** Whether [password] opens [locked], without returning the content. */
    fun verify(locked: LockedContent, password: String): Boolean =
        try {
            decrypt(locked, password)
            true
        } catch (_: WrongPasswordException) {
            false
        }

    fun clearCache() = synchronized(keyCache) { keyCache.clear() }

    private fun deriveKey(password: String, salt: ByteArray, rounds: Int): ByteArray {
        val cacheKey = password to encoder.encodeToString(salt) + ":" + rounds
        synchronized(keyCache) { keyCache[cacheKey]?.let { return it } }
        val spec = PBEKeySpec(password.toCharArray(), salt, rounds, KEY_BITS)
        val key = SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(spec).encoded
        spec.clearPassword()
        synchronized(keyCache) { keyCache[cacheKey] = key }
        return key
    }

    companion object {
        const val DEFAULT_ITERATIONS = 210_000
        private const val SALT_BYTES = 16
        private const val NONCE_BYTES = 12
        private const val KEY_BITS = 256
        private const val TAG_BITS = 128
    }
}
