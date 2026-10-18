package com.example.opennotes.data.crypto

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import com.example.opennotes.core.model.NoteJson
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import java.io.File
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The data key wrapped by a key that never leaves this device's Android Keystore. */
@Serializable
data class DeviceWrappedKey(
    /** Base64 GCM nonce chosen by the keystore. */
    val nonce: String,
    /** Base64 AES-256-GCM(deviceKey, dataKey) || tag. */
    val wrappedKey: String,
)

/** The data key wrapped by a key derived from the user's password (portable to other devices). */
@Serializable
data class PasswordWrappedKey(
    val kdf: String = "pbkdf2-sha256",
    val iterations: Int,
    val salt: String,
    /** Base64 nonce || AES-256-GCM(passwordKey, dataKey) || tag. */
    val wrappedKey: String,
    val hint: String? = null,
)

/** Contents of `files/encryption.json`. See docs/FORMAT.md ("Encryption at rest"). */
@Serializable
data class KeyFile(
    val version: Int = 1,
    val device: DeviceWrappedKey,
    val password: PasswordWrappedKey? = null,
)

/**
 * Owns the random 256 bit data key that encrypts the database and all attachment files.
 *
 * - On this device the key is wrapped with an Android Keystore key, so the app can open the
 *   (always encrypted) data without asking for anything.
 * - Optionally the key is also wrapped with the user's password. That copy is what makes the
 *   data readable elsewhere: encrypted backups, a restored phone backup, and later sync.
 */
class EncryptionManager(context: Context, private val iterations: Int = DEFAULT_ITERATIONS) {
    private val keyFile = File(context.filesDir, "encryption.json")
    private val pendingFile = File(context.filesDir, "encryption.json.pending")
    private var pendingKey: ByteArray? = null

    /** Whether the data has been encrypted (a key exists). */
    val isSetUp: Boolean get() = keyFile.exists()

    /** The data key of this process, available after [loadWithDeviceKey] or [recoverWithPassword]. */
    @Volatile
    var dataKey: ByteArray? = null
        private set

    val hasPassword: Boolean get() = read()?.password != null
    val hint: String? get() = read()?.password?.hint

    /** The password-protected copy of the data key, embedded in encrypted backups. */
    val passwordWrappedKey: PasswordWrappedKey? get() = read()?.password

    /** Unlocks silently with the device key. False if the keystore key is gone (e.g. restored backup). */
    fun loadWithDeviceKey(): Boolean {
        val file = read() ?: return false
        return try {
            dataKey = deviceDecrypt(file.device)
            true
        } catch (_: Exception) {
            false
        }
    }

    /** Recovers the data key with the password and protects it with this device's keystore again. */
    suspend fun recoverWithPassword(password: String): Boolean = withContext(Dispatchers.Default) {
        val file = read() ?: return@withContext false
        val wrapped = file.password ?: return@withContext false
        val key = try {
            unwrapWithPassword(wrapped, password)
        } catch (_: WrongPasswordException) {
            return@withContext false
        }
        write(file.copy(device = deviceEncrypt(key, rotate = true)), keyFile)
        dataKey = key
        true
    }

    /** Creates a new data key (device protected) that only takes effect with [commitPendingKey]. */
    fun preparePendingKey(): ByteArray {
        val key = Aead.randomBytes(32)
        write(KeyFile(device = deviceEncrypt(key, rotate = true)), pendingFile)
        pendingKey = key
        return key
    }

    fun commitPendingKey() {
        if (pendingFile.exists()) check(pendingFile.renameTo(keyFile)) { "Could not store the key" }
        dataKey = pendingKey ?: read()?.let { runCatching { deviceDecrypt(it.device) }.getOrNull() }
        pendingKey = null
    }

    fun discardPendingKey() {
        pendingFile.delete()
        pendingKey = null
    }

    /** Sets or changes the password protecting the data key. No data needs to be re-encrypted. */
    suspend fun setPassword(password: String, hint: String?) = withContext(Dispatchers.Default) {
        val key = checkNotNull(dataKey) { "Data key not loaded" }
        val file = checkNotNull(read())
        write(file.copy(password = passwordWrap(key, password, hint)), keyFile)
    }

    /** Opens a password-protected data key, e.g. from an encrypted backup. */
    fun unwrapWithPassword(wrapped: PasswordWrappedKey, password: String): ByteArray {
        val passwordKey = Aead.deriveKey(password, Base64.getDecoder().decode(wrapped.salt), wrapped.iterations)
        return Aead.decrypt(passwordKey, Base64.getDecoder().decode(wrapped.wrappedKey))
    }

    private fun passwordWrap(key: ByteArray, password: String, hint: String?): PasswordWrappedKey {
        val salt = Aead.randomBytes(16)
        val passwordKey = Aead.deriveKey(password, salt, iterations)
        return PasswordWrappedKey(
            iterations = iterations,
            salt = Base64.getEncoder().encodeToString(salt),
            wrappedKey = Base64.getEncoder().encodeToString(Aead.encrypt(passwordKey, key)),
            hint = hint?.trim()?.ifEmpty { null },
        )
    }

    // region Android Keystore

    private fun keystore() = KeyStore.getInstance(KEYSTORE).apply { load(null) }

    private fun deviceKey(rotate: Boolean): SecretKey {
        val store = keystore()
        if (!rotate) (store.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private fun deviceEncrypt(key: ByteArray, rotate: Boolean): DeviceWrappedKey {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, deviceKey(rotate))
        val wrapped = cipher.doFinal(key)
        return DeviceWrappedKey(
            nonce = Base64.getEncoder().encodeToString(cipher.iv),
            wrappedKey = Base64.getEncoder().encodeToString(wrapped),
        )
    }

    private fun deviceDecrypt(wrapped: DeviceWrappedKey): ByteArray {
        val key = keystore().getKey(ALIAS, null) as? SecretKey ?: error("No device key")
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(Aead.TAG_BITS, Base64.getDecoder().decode(wrapped.nonce)))
        return cipher.doFinal(Base64.getDecoder().decode(wrapped.wrappedKey))
    }

    // endregion

    private fun read(): KeyFile? =
        if (keyFile.exists()) NoteJson.decodeFromString(KeyFile.serializer(), keyFile.readText()) else null

    private fun write(file: KeyFile, target: File) {
        val tmp = File(target.path + ".tmp")
        tmp.writeText(NoteJson.encodeToString(KeyFile.serializer(), file))
        check(tmp.renameTo(target)) { "Could not store the key" }
    }

    companion object {
        const val DEFAULT_ITERATIONS = 210_000
        private const val KEYSTORE = "AndroidKeyStore"
        private const val ALIAS = "open-notes-device-key"
    }
}
