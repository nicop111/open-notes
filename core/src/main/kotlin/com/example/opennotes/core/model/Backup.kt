package com.example.opennotes.core.model

import kotlinx.serialization.Serializable

/**
 * Manifest of a backup archive. An archive is a zip file containing:
 *
 *  - `manifest.json`   – this object
 *  - `folders.json`    – list of [Folder]
 *  - `notes.json`      – list of [Note] (documents inline)
 *  - `attachments.json`– list of [Attachment]
 *  - `attachments/<id>`– raw attachment bytes
 *
 * The same records are intended to be the payloads of the future sync protocol
 * (encrypted per record), so a backup is effectively an offline "full sync".
 */
@Serializable
data class BackupManifest(
    val format: String = FORMAT,
    val version: Int = VERSION,
    val exportedAt: Long,
    val noteCount: Int,
    val app: String = "open-notes-android",
) {
    companion object {
        const val FORMAT = "open-notes-backup"
        const val VERSION = 1
    }
}
