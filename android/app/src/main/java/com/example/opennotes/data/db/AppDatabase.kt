package com.example.opennotes.data.db

import android.content.Context
import androidx.room.AutoMigration
import androidx.room.Database
import androidx.room.Room
import androidx.room.RoomDatabase
import net.zetetic.database.sqlcipher.SupportOpenHelperFactory

@Database(
    entities = [
        FolderEntity::class,
        NoteEntity::class,
        NoteFtsEntity::class,
        NoteTagEntity::class,
        AttachmentEntity::class,
        SmartFolderEntity::class,
        SyncAccountEntity::class,
        SyncRecordStateEntity::class,
        SyncUnreadableEntity::class,
        ClipEntity::class,
        SettingsEntity::class,
        LanCounterEntity::class,
        RecordSeqEntity::class,
        LanPeerEntity::class,
        LanPeerRecordEntity::class,
    ],
    version = 9,
    exportSchema = true,
    autoMigrations = [AutoMigration(from = 1, to = 2), AutoMigration(from = 2, to = 3), AutoMigration(from = 3, to = 4), AutoMigration(from = 4, to = 5),
        AutoMigration(from = 5, to = 6), AutoMigration(from = 6, to = 7), AutoMigration(from = 7, to = 8),
        AutoMigration(from = 8, to = 9),
    ],
)
abstract class AppDatabase : RoomDatabase() {
    abstract fun folderDao(): FolderDao
    abstract fun noteDao(): NoteDao
    abstract fun tagDao(): TagDao
    abstract fun attachmentDao(): AttachmentDao
    abstract fun smartFolderDao(): SmartFolderDao
    abstract fun syncDao(): SyncDao
    abstract fun clipDao(): ClipDao

    companion object {
        const val NAME = "open-notes.db"

        /**
         * Opens the database through SQLCipher. With [key] it is encrypted with that raw 256 bit
         * key; without, SQLCipher behaves like plain SQLite.
         */
        fun create(context: Context, key: ByteArray?): AppDatabase {
            System.loadLibrary("sqlcipher")
            return Room.databaseBuilder(context, AppDatabase::class.java, NAME)
                .openHelperFactory(SupportOpenHelperFactory(sqlcipherKey(key)))
                .addCallback(lanCallback)
                .build()
        }

        /** Record tables and their sync type names. */
        private val RECORD_TABLES = listOf(
            "folders" to "folder", "notes" to "note", "attachments" to "attachment",
            "smart_folders" to "smartFolder", "clips" to "clip", "settings" to "settings",
        )

        /**
         * LAN sync (decision 0021): every write that changes a record's `revision` stamps it with
         * the next value of the local change counter. Triggers cover every write path. The
         * stamp uses DELETE + INSERT, because a conflict clause inside a trigger would be
         * overridden by the outer statement's (upserts).
         */
        val LAN_TRIGGERS: List<String> = RECORD_TABLES.flatMap { (table, type) ->
            val stamp = "UPDATE lan_counter SET value = value + 1; " +
                "DELETE FROM record_seq WHERE type = '$type' AND id = NEW.id; " +
                "INSERT INTO record_seq (type, id, localSeq) VALUES ('$type', NEW.id, (SELECT value FROM lan_counter));"
            listOf(
                "CREATE TRIGGER IF NOT EXISTS ${table}_seq_insert AFTER INSERT ON $table BEGIN $stamp END",
                "CREATE TRIGGER IF NOT EXISTS ${table}_seq_update AFTER UPDATE OF revision ON $table " +
                    "WHEN NEW.revision IS NOT OLD.revision BEGIN $stamp END",
                "CREATE TRIGGER IF NOT EXISTS ${table}_seq_delete AFTER DELETE ON $table BEGIN " +
                    "DELETE FROM record_seq WHERE type = '$type' AND id = OLD.id; " +
                    "DELETE FROM lan_peer_records WHERE type = '$type' AND id = OLD.id; END",
            )
        }

        /** Creates the triggers and stamps records that have none yet (after the upgrade to v9). */
        private val lanCallback = object : RoomDatabase.Callback() {
            override fun onOpen(db: androidx.sqlite.db.SupportSQLiteDatabase) {
                db.beginTransaction()
                try {
                    db.execSQL("INSERT OR IGNORE INTO lan_counter (id, value) VALUES (1, 0)")
                    LAN_TRIGGERS.forEach(db::execSQL)
                    val unstamped = RECORD_TABLES.joinToString(" UNION ALL ") { (table, type) ->
                        "SELECT '$type' AS type, id FROM $table WHERE id NOT IN " +
                            "(SELECT id FROM record_seq WHERE type = '$type')"
                    }
                    db.execSQL(
                        "INSERT INTO record_seq (type, id, localSeq) SELECT type, id, " +
                            "(SELECT value FROM lan_counter) + ROW_NUMBER() OVER () FROM ($unstamped)",
                    )
                    db.execSQL("UPDATE lan_counter SET value = (SELECT COALESCE(MAX(localSeq), value) FROM record_seq)")
                    db.setTransactionSuccessful()
                } finally {
                    db.endTransaction()
                }
            }
        }

        /** SQLCipher raw key syntax (skips SQLCipher's own key derivation), or empty for no encryption. */
        fun sqlcipherKey(key: ByteArray?): ByteArray =
            if (key == null) ByteArray(0) else "x'${key.joinToString("") { "%02x".format(it) }}'".toByteArray()
    }
}
