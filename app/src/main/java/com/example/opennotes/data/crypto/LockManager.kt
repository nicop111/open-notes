package com.example.opennotes.data.crypto

import android.content.Context
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import com.example.opennotes.core.model.LockedContent
import com.example.opennotes.core.model.NoteDocument
import com.example.opennotes.core.model.NoteJson
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.withContext

private val Context.lockStore by preferencesDataStore(name = "lock")

/**
 * The notes password (one for all locked notes, like Apple Notes) and the unlocked session.
 *
 * The password itself is never stored. A small encrypted "verifier" lets us check a password
 * before using it. While unlocked, the password is kept in memory only.
 */
class LockManager(private val context: Context, val crypto: NoteCrypto = NoteCrypto()) {
    private object Keys {
        val verifier = stringPreferencesKey("verifier")
        val hint = stringPreferencesKey("hint")
    }

    private val _password = MutableStateFlow<String?>(null)
    val isUnlocked: StateFlow<Boolean> get() = unlockedState.asStateFlow()
    private val unlockedState = MutableStateFlow(false)

    /** Current session password, or null when locked. */
    val sessionPassword: String? get() = _password.value

    val hasPassword: Flow<Boolean> = context.lockStore.data.map { it[Keys.verifier] != null }
    val hint: Flow<String?> = context.lockStore.data.map { it[Keys.hint] }

    private var backgroundedAt: Long? = null

    suspend fun setPassword(password: String, hint: String?) = withContext(Dispatchers.Default) {
        val verifier = crypto.encrypt(NoteDocument.fromPlainText(VERIFIER_TEXT), password)
        context.lockStore.edit {
            it[Keys.verifier] = NoteJson.encodeToString(LockedContent.serializer(), verifier)
            if (hint.isNullOrBlank()) it.remove(Keys.hint) else it[Keys.hint] = hint.trim()
        }
        startSession(password)
    }

    /** Checks the password and starts an unlocked session. */
    suspend fun unlock(password: String): Boolean = withContext(Dispatchers.Default) {
        val stored = context.lockStore.data.first()[Keys.verifier] ?: return@withContext false
        val verifier = NoteJson.decodeFromString(LockedContent.serializer(), stored)
        val ok = crypto.verify(verifier, password)
        if (ok) startSession(password)
        ok
    }

    fun lockNow() {
        _password.value = null
        unlockedState.value = false
        crypto.clearCache()
    }

    private fun startSession(password: String) {
        _password.value = password
        unlockedState.value = true
    }

    fun onAppBackgrounded(now: Long = System.currentTimeMillis()) {
        backgroundedAt = now
    }

    /** Locked notes lock again when the app was in the background for a while. */
    fun onAppForegrounded(now: Long = System.currentTimeMillis()) {
        val since = backgroundedAt ?: return
        backgroundedAt = null
        if (now - since > AUTO_LOCK_MS) lockNow()
    }

    companion object {
        private const val VERIFIER_TEXT = "open-notes-password-verifier"
        const val AUTO_LOCK_MS = 5 * 60 * 1000L
    }
}
