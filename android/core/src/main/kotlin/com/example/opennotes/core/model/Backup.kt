package com.example.opennotes.core.model

/**
 * Manifest of a backup archive or shared note file (spec/FORMAT.md, "Backup archive").
 * Archives are read and written by the Rust core (`exportBackupFile` / `importBackupFile`).
 */
data class BackupManifest(
    val format: String = FORMAT,
    val version: Int = VERSION,
    val exportedAt: Long,
    val noteCount: Int,
    val app: String = "open-notes-android",
) {
    companion object {
        const val FORMAT = "open-notes-backup"

        /** A single shared note (".opennote" file): same layout, one note, no folders. */
        const val NOTE_FORMAT = "open-notes-note"
        const val NOTE_MIME_TYPE = "application/vnd.opennotes.note+zip"
        const val VERSION = 1
    }
}
