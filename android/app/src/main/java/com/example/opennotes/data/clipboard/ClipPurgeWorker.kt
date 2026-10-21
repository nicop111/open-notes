package com.example.opennotes.data.clipboard

import android.content.Context
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.StartState
import kotlinx.coroutines.flow.first
import java.util.concurrent.TimeUnit

/**
 * Deletes expired clips while the app is closed. Android may run it a little late (doze), so
 * the app also purges on start and whenever it shows clips.
 */
class ClipPurgeWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val app = applicationContext as OpenNotesApp
        val state = app.startState.first { it is StartState.Ready || it is StartState.Failed || it is StartState.NeedsPassword }
        if (state is StartState.Ready) app.container.clipboard.purgeExpired()
        return Result.success()
    }

    companion object {
        private const val NAME = "open-notes-clip-purge"

        /** Runs once at [at] (the next expiry), or never if there are no clips. */
        fun schedule(context: Context, at: Long?) {
            val work = WorkManager.getInstance(context)
            if (at == null) {
                work.cancelUniqueWork(NAME)
                return
            }
            val request = OneTimeWorkRequestBuilder<ClipPurgeWorker>()
                .setInitialDelay((at - System.currentTimeMillis()).coerceAtLeast(0), TimeUnit.MILLISECONDS)
                .build()
            work.enqueueUniqueWork(NAME, ExistingWorkPolicy.REPLACE, request)
        }
    }
}
