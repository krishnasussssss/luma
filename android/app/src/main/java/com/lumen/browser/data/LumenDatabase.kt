package com.lumen.browser.data

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper

class LumenDatabase(context: Context) :
    SQLiteOpenHelper(context, "lumen_android.db", null, 1) {

    override fun onCreate(db: SQLiteDatabase) {
        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                visit_count INTEGER NOT NULL DEFAULT 1,
                last_visited INTEGER NOT NULL
            )
            """.trimIndent()
        )
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_history_last ON history(last_visited DESC)")

        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS bookmarks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                url TEXT NOT NULL UNIQUE,
                title TEXT NOT NULL,
                created_at INTEGER NOT NULL
            )
            """.trimIndent()
        )
        db.execSQL("CREATE INDEX IF NOT EXISTS idx_bookmarks_created ON bookmarks(created_at DESC)")

        db.execSQL(
            """
            CREATE TABLE IF NOT EXISTS downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                filename TEXT NOT NULL,
                url TEXT NOT NULL,
                mime_type TEXT NOT NULL,
                created_at INTEGER NOT NULL
            )
            """.trimIndent()
        )
    }

    override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) = Unit

    private fun isRecordable(url: String): Boolean =
        url.startsWith("https://", ignoreCase = true) || url.startsWith("http://", ignoreCase = true)

    fun recordVisit(url: String, title: String) {
        if (!isRecordable(url)) return
        val now = System.currentTimeMillis() / 1000L
        val cleanTitle = title.trim().ifEmpty { url }
        val db = writableDatabase
        db.rawQuery("SELECT id, visit_count FROM history WHERE url = ?", arrayOf(url)).use { c ->
            if (c.moveToFirst()) {
                val id = c.getLong(0)
                val count = c.getInt(1) + 1
                val cv = ContentValues().apply {
                    put("title", cleanTitle)
                    put("visit_count", count)
                    put("last_visited", now)
                }
                db.update("history", cv, "id = ?", arrayOf(id.toString()))
                return
            }
        }
        val cv = ContentValues().apply {
            put("url", url)
            put("title", cleanTitle)
            put("visit_count", 1)
            put("last_visited", now)
        }
        db.insertWithOnConflict("history", null, cv, SQLiteDatabase.CONFLICT_REPLACE)
    }

    fun searchHistory(query: String, limit: Int = 60): List<HistoryEntry> {
        val db = readableDatabase
        val rows = mutableListOf<HistoryEntry>()
        val trimmed = query.trim()
        val cursor = if (trimmed.isEmpty()) {
            db.rawQuery(
                "SELECT id, url, title, visit_count, last_visited FROM history ORDER BY last_visited DESC LIMIT ?",
                arrayOf(limit.toString()),
            )
        } else {
            val like = "%$trimmed%"
            db.rawQuery(
                "SELECT id, url, title, visit_count, last_visited FROM history WHERE url LIKE ? OR title LIKE ? ORDER BY visit_count DESC, last_visited DESC LIMIT ?",
                arrayOf(like, like, limit.toString()),
            )
        }
        cursor.use { c ->
            while (c.moveToNext()) {
                rows.add(
                    HistoryEntry(
                        id = c.getLong(0),
                        url = c.getString(1),
                        title = c.getString(2),
                        visitCount = c.getInt(3),
                        lastVisited = c.getLong(4),
                    )
                )
            }
        }
        return rows
    }

    fun deleteHistoryEntry(id: Long) {
        writableDatabase.delete("history", "id = ?", arrayOf(id.toString()))
    }

    fun clearHistory() {
        writableDatabase.delete("history", null, null)
    }

    fun isBookmarked(url: String): Boolean {
        if (!isRecordable(url)) return false
        readableDatabase.rawQuery(
            "SELECT 1 FROM bookmarks WHERE url = ? LIMIT 1",
            arrayOf(url),
        ).use { c ->
            return c.moveToFirst()
        }
    }

    fun toggleBookmark(url: String, title: String): Boolean {
        if (!isRecordable(url)) return false
        val db = writableDatabase
        return if (isBookmarked(url)) {
            db.delete("bookmarks", "url = ?", arrayOf(url))
            false
        } else {
            val cv = ContentValues().apply {
                put("url", url)
                put("title", title.trim().ifEmpty { url })
                put("created_at", System.currentTimeMillis() / 1000L)
            }
            db.insertWithOnConflict("bookmarks", null, cv, SQLiteDatabase.CONFLICT_REPLACE)
            true
        }
    }

    fun deleteBookmark(id: Long) {
        writableDatabase.delete("bookmarks", "id = ?", arrayOf(id.toString()))
    }

    fun listBookmarks(): List<BookmarkEntry> {
        val rows = mutableListOf<BookmarkEntry>()
        readableDatabase.rawQuery(
            """
            SELECT b.id, b.url, b.title, b.created_at, h.last_visited
            FROM bookmarks b
            LEFT JOIN history h ON h.url = b.url
            ORDER BY b.created_at DESC, b.id DESC
            LIMIT 500
            """.trimIndent(),
            null,
        ).use { c ->
            while (c.moveToNext()) {
                rows.add(
                    BookmarkEntry(
                        id = c.getLong(0),
                        url = c.getString(1),
                        title = c.getString(2),
                        createdAt = c.getLong(3),
                        lastVisited = if (c.isNull(4)) null else c.getLong(4),
                    )
                )
            }
        }
        return rows
    }

    fun recordDownload(filename: String, url: String, mimeType: String) {
        val cv = ContentValues().apply {
            put("filename", filename)
            put("url", url)
            put("mime_type", mimeType)
            put("created_at", System.currentTimeMillis() / 1000L)
        }
        writableDatabase.insert("downloads", null, cv)
    }

    fun listDownloads(): List<DownloadEntry> {
        val rows = mutableListOf<DownloadEntry>()
        readableDatabase.rawQuery(
            "SELECT id, filename, url, mime_type, created_at FROM downloads ORDER BY created_at DESC LIMIT 100",
            null,
        ).use { c ->
            while (c.moveToNext()) {
                rows.add(
                    DownloadEntry(
                        id = c.getLong(0),
                        filename = c.getString(1),
                        url = c.getString(2),
                        mimeType = c.getString(3),
                        createdAt = c.getLong(4),
                    )
                )
            }
        }
        return rows
    }

    fun clearDownloads() {
        writableDatabase.delete("downloads", null, null)
    }
}
