package com.example.opennotes.data.update

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.util.Log
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ProcessLifecycleOwner
import com.example.opennotes.BuildConfig
import com.example.opennotes.data.settings.SettingsRepository
import com.example.opennotes.ffi.UpdateInfo
import com.example.opennotes.ffi.updateCheck
import com.example.opennotes.ffi.updateDownload
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File

/** What the update check knows (decision 0023). */
sealed interface UpdateState {
    /** No update known (never checked, or up to date). */
    data object None : UpdateState
    data object Checking : UpdateState
    /** A newer release; [info.downloadUrl] is its APK. */
    data class Available(val info: UpdateInfo) : UpdateState
    data class Downloading(val info: UpdateInfo) : UpdateState
    /** Handed to Android's installer; the app restarts when it is done. */
    data class Installing(val info: UpdateInfo) : UpdateState
    /** Android wants the user to confirm the installation ([confirm] shows its dialog). */
    data class NeedsConfirmation(val info: UpdateInfo, val confirm: Intent) : UpdateState
    data class Failed(val info: UpdateInfo?, val message: String) : UpdateState
}

/**
 * Updates from the GitHub releases (decision 0023): a check at most once a day (app start and
 * [UpdateWorker]) through the core, an icon next to the sync icon while an update is known, and
 * installing the APK through [PackageInstaller] – right away with "install automatically",
 * else when the user taps "Update" in Settings. Android checks that the new APK is signed with
 * the same key. The first update usually needs the user's confirmation; after that Android lets
 * the app update itself silently.
 */
class UpdateManager(
    private val context: Context,
    private val settings: SettingsRepository,
    private val scope: CoroutineScope,
) {
    private val prefs = context.getSharedPreferences("updates", Context.MODE_PRIVATE)
    private val lock = Mutex()

    private val _state = MutableStateFlow<UpdateState>(UpdateState.None)
    val state: StateFlow<UpdateState> = _state.asStateFlow()

    /** Last time GitHub answered, in ms (0: never). */
    private val _lastCheck = MutableStateFlow(prefs.getLong(KEY_LAST_CHECK, 0))
    val lastCheck: StateFlow<Long> = _lastCheck.asStateFlow()

    /** The update icon asks the app to open Settings at the update section. */
    private val _openRequests = MutableSharedFlow<Unit>(extraBufferCapacity = 1)
    val openRequests: SharedFlow<Unit> = _openRequests
    fun requestOpen() {
        _openRequests.tryEmit(Unit)
    }

    /** Self-built and changed builds are no releases and get no updates. */
    val isReleaseBuild: Boolean = Regex("""v\d{8}-[0-9a-f]{7}""").matches(BuildConfig.VERSION_NAME)

    init {
        // An update found before keeps its icon until the app's version changes (by this
        // updater, Obtainium or a manual install); then the next check decides again.
        if (prefs.getString(KEY_CHECKED_VERSION, null) == BuildConfig.VERSION_NAME) {
            stored()?.let { _state.value = UpdateState.Available(it) }
        } else {
            prefs.edit().clear().apply()
            _lastCheck.value = 0
        }
    }

    /** Checks if the daily check is on and the last one is a day old. */
    suspend fun checkIfDue() {
        if (!settings.settings.first().updateCheck) return
        if (System.currentTimeMillis() - _lastCheck.value < CHECK_INTERVAL_MS) {
            // Known update, "install automatically" turned on since: install it now.
            val current = _state.value
            if (current is UpdateState.Available && settings.settings.first().autoUpdate) install(current.info)
            return
        }
        check()
    }

    /** Asks GitHub now (Settings → "Check now", and [checkIfDue]). */
    suspend fun check() {
        if (!isReleaseBuild) return
        val found = lock.withLock {
            if (_state.value.busy) return
            val before = _state.value
            _state.value = UpdateState.Checking
            try {
                val info = withContext(Dispatchers.IO) {
                    updateCheck("android", BuildConfig.VERSION_NAME, BuildConfig.VERSION_CODE.toLong())
                }
                store(info)
                _state.value = info?.let { UpdateState.Available(it) } ?: UpdateState.None
                info
            } catch (e: Exception) {
                Log.i(TAG, "update check failed: ${e.message}")
                _state.value = (before as? UpdateState.Available) ?: UpdateState.Failed(null, "Couldn't reach GitHub")
                null
            }
        }
        if (found != null && settings.settings.first().autoUpdate) install(found)
    }

    /** Downloads the APK and hands it to Android's installer. */
    suspend fun install(info: UpdateInfo) {
        val url = info.downloadUrl ?: run {
            _state.value = UpdateState.Failed(info, "This release has no Android app")
            return
        }
        lock.withLock {
            if (_state.value.busy) return
            _state.value = UpdateState.Downloading(info)
        }
        try {
            val apk = withContext(Dispatchers.IO) {
                val dir = File(context.cacheDir, "updates").apply { deleteRecursively(); mkdirs() }
                File(dir, "update.apk").also { updateDownload(url, it.path) }
            }
            withContext(Dispatchers.IO) { checkApk(apk) }
            _state.value = UpdateState.Installing(info)
            withContext(Dispatchers.IO) { commit(apk) }
        } catch (e: Exception) {
            Log.i(TAG, "update failed: ${e.message}")
            _state.value = UpdateState.Failed(info, e.message ?: "The update failed")
        }
    }

    /** Same app, newer version – Android checks the signature itself when installing. */
    private fun checkApk(apk: File) {
        val archive = context.packageManager.getPackageArchiveInfo(apk.path, PackageManager.PackageInfoFlags.of(0))
            ?: error("The download is not an app")
        check(archive.packageName == context.packageName) { "The download is a different app" }
        check(archive.longVersionCode > BuildConfig.VERSION_CODE) { "The download is not newer than this version" }
    }

    private fun commit(apk: File) {
        val installer = context.packageManager.packageInstaller
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(context.packageName)
            // Once Open Notes installed itself, Android lets it update without asking.
            setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            setSize(apk.length())
        }
        val id = installer.createSession(params)
        installer.openSession(id).use { session ->
            session.openWrite("open-notes.apk", 0, apk.length()).use { out ->
                apk.inputStream().use { it.copyTo(out) }
                session.fsync(out)
            }
            val callback = PendingIntent.getBroadcast(
                context,
                id,
                Intent(context, UpdateInstallReceiver::class.java),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
            )
            session.commit(callback.intentSender)
        }
    }

    /** The installer's answer ([UpdateInstallReceiver]). */
    internal fun onInstallResult(intent: Intent) {
        val info = (_state.value as? UpdateState.Installing)?.info ?: stored() ?: return
        when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val confirm = intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java) ?: return
                confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                _state.value = UpdateState.NeedsConfirmation(info, confirm)
                // Shown at once if the app is on screen; else the icon and Settings offer it.
                if (foreground) runCatching { context.startActivity(confirm) }
            }
            PackageInstaller.STATUS_SUCCESS -> _state.value = UpdateState.None
            PackageInstaller.STATUS_FAILURE_ABORTED -> _state.value = UpdateState.Available(info)
            else -> {
                val message = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                _state.value = UpdateState.Failed(info, message?.let { "Android refused the update: $it" } ?: "Android refused the update")
            }
        }
    }

    /** Shows Android's confirmation of a waiting installation. */
    fun confirm(state: UpdateState.NeedsConfirmation) {
        _state.value = UpdateState.Installing(state.info)
        runCatching { context.startActivity(state.confirm) }.onFailure {
            _state.value = UpdateState.Available(state.info)
        }
    }

    /** Whether one of the app's screens is visible (only then may it show the installer's dialog). */
    private val foreground: Boolean
        get() = ProcessLifecycleOwner.get().lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)

    fun checkInBackground() {
        scope.launch { checkIfDue() }
    }

    fun installInBackground(info: UpdateInfo) {
        scope.launch { install(info) }
    }

    fun checkNowInBackground() {
        scope.launch { check() }
    }

    private fun store(info: UpdateInfo?) {
        val now = System.currentTimeMillis()
        _lastCheck.value = now
        prefs.edit().apply {
            putLong(KEY_LAST_CHECK, now)
            putString(KEY_CHECKED_VERSION, BuildConfig.VERSION_NAME)
            if (info == null) {
                remove(KEY_VERSION)
            } else {
                putString(KEY_VERSION, info.version)
                putString(KEY_PAGE, info.pageUrl)
                putString(KEY_NOTES, info.notes)
                putString(KEY_FILE, info.fileName)
                putString(KEY_URL, info.downloadUrl)
                putLong(KEY_SIZE, info.size.toLong())
            }
        }.apply()
    }

    private fun stored(): UpdateInfo? {
        val version = prefs.getString(KEY_VERSION, null) ?: return null
        return UpdateInfo(
            version = version,
            pageUrl = prefs.getString(KEY_PAGE, null) ?: return null,
            notes = prefs.getString(KEY_NOTES, "").orEmpty(),
            fileName = prefs.getString(KEY_FILE, null),
            downloadUrl = prefs.getString(KEY_URL, null),
            size = prefs.getLong(KEY_SIZE, 0).toULong(),
        )
    }

    private val UpdateState.busy: Boolean
        get() = this is UpdateState.Checking || this is UpdateState.Downloading || this is UpdateState.Installing

    companion object {
        private const val TAG = "Updates"
        const val CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000L
        private const val KEY_LAST_CHECK = "last_check"
        private const val KEY_CHECKED_VERSION = "checked_version"
        private const val KEY_VERSION = "version"
        private const val KEY_PAGE = "page"
        private const val KEY_NOTES = "notes"
        private const val KEY_FILE = "file"
        private const val KEY_URL = "url"
        private const val KEY_SIZE = "size"

        /** Gets updates through Obtainium instead (it reads the same GitHub releases). */
        const val OBTAINIUM_LINK = "obtainium://add/https://github.com/nicop111/open-notes"
    }
}
