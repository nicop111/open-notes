package com.example.opennotes.data.db

import android.content.Context
import java.io.File

/** Converts the database between plain and encrypted using SQLCipher's `sqlcipher_export`. */
object DatabaseEncryption {

    /**
     * Writes a copy of the open database, encrypted with [newKey] (null = unencrypted), to
     * [target] and closes the database. The live file is untouched until the copy is swapped in.
     */
    fun exportCopy(db: AppDatabase, target: File, newKey: ByteArray?) {
        target.delete()
        val connection = db.openHelper.writableDatabase
        val version = connection.query("PRAGMA user_version").use { it.moveToFirst(); it.getInt(0) }
        val keyLiteral = String(AppDatabase.sqlcipherKey(newKey))
        connection.execSQL("ATTACH DATABASE '${target.path.replace("'", "''")}' AS rekeyed KEY \"$keyLiteral\"")
        connection.query("SELECT sqlcipher_export('rekeyed')").use { it.moveToFirst() }
        connection.execSQL("PRAGMA rekeyed.user_version = $version")
        connection.execSQL("DETACH DATABASE rekeyed")
        db.close()
    }

    /** Replaces the live database file with [replacement]. */
    fun swapIn(context: Context, replacement: File) {
        val current = context.getDatabasePath(AppDatabase.NAME)
        for (suffix in listOf("", "-wal", "-shm", "-journal")) File(current.path + suffix).delete()
        check(replacement.renameTo(current)) { "Could not replace the database" }
    }
}
