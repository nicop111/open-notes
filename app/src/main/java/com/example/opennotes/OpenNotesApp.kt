package com.example.opennotes

import android.app.Application
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

class OpenNotesApp : Application() {
    lateinit var container: AppContainer
        private set

    /** Scope for work that must outlive a screen, e.g. saving a note after leaving the editor. */
    val appScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    override fun onCreate() {
        super.onCreate()
        container = AppContainer(this)
        appScope.launch { container.notes.purgeExpiredTrash() }
    }
}
