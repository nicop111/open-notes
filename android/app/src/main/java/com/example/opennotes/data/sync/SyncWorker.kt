package com.example.opennotes.data.sync

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.NetworkType
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import com.example.opennotes.OpenNotesApp
import com.example.opennotes.StartState
import kotlinx.coroutines.flow.first
import java.util.concurrent.TimeUnit

/**
 * Background sync while the app is closed: Android allows periodic work at most every 15 minutes
 * (instant background sync would need UnifiedPush, spec/SYNC.md "Platform notes").
 */
class SyncWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        val app = applicationContext as OpenNotesApp
        val state = app.startState.first { it is StartState.Ready || it is StartState.Failed || it is StartState.NeedsPassword }
        if (state !is StartState.Ready) return Result.success()
        return when (app.container.sync.syncNow()) {
            is SyncStatus.Offline -> Result.retry()
            else -> Result.success()
        }
    }

    companion object {
        private const val NAME = "open-notes-sync"

        fun schedule(context: Context) {
            val request = PeriodicWorkRequestBuilder<SyncWorker>(15, TimeUnit.MINUTES)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .build()
            WorkManager.getInstance(context).enqueueUniquePeriodicWork(NAME, ExistingPeriodicWorkPolicy.KEEP, request)
        }

        fun cancel(context: Context) {
            WorkManager.getInstance(context).cancelUniqueWork(NAME)
        }
    }
}
