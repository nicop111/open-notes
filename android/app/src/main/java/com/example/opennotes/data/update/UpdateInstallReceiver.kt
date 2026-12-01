package com.example.opennotes.data.update

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import com.example.opennotes.OpenNotesApp

/** Receives Android's answer to an update installation ([UpdateManager.commit]). */
class UpdateInstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        (context.applicationContext as OpenNotesApp).updates.onInstallResult(intent)
    }
}
