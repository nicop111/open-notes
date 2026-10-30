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
    ],
    version = 8,
    exportSchema = true,
    autoMigrations = [AutoMigration(from = 1, to = 2), AutoMigration(from = 2, to = 3), AutoMigration(from = 3, to = 4), AutoMigration(from = 4, to = 5),
        AutoMigration(from = 5, to = 6), AutoMigration(from = 6, to = 7), AutoMigration(from = 7, to = 8),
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
                .build()
        }

        /** SQLCipher raw key syntax (skips SQLCipher's own key derivation), or empty for no encryption. */
        fun sqlcipherKey(key: ByteArray?): ByteArray =
            if (key == null) ByteArray(0) else "x'${key.joinToString("") { "%02x".format(it) }}'".toByteArray()
    }
}
