use anyhow::{Context, Result};
use myreader_core::{Chapter, Manga, ReadingMode, SourceBackend};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// A recently-read comic entry persisted in history.
#[derive(Debug, Clone)]
pub struct HistoryEntry {
    pub manga_id: String,
    pub manga_title: String,
    pub thumbnail_url: String,
    pub chapter_id: String,
    pub chapter_name: String,
    pub last_read_at: i64,
}

/// Recent chapter update for a library comic.
#[derive(Debug, Clone)]
pub struct UpdateEntry {
    pub manga_id: String,
    pub manga_title: String,
    pub thumbnail_url: String,
    pub chapter_id: String,
    pub chapter_name: String,
    pub read: bool,
}

/// High-speed SQLite storage backed by WAL mode and memory-mapped I/O.
#[derive(Clone)]
pub struct AppDatabase {
    conn: Arc<Mutex<Connection>>,
}

impl AppDatabase {
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("Failed to open SQLite DB at {}", db_path.display()))?;

        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             PRAGMA foreign_keys = ON;
             PRAGMA cache_size = -16384;",
        )?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS manga (
                id TEXT PRIMARY KEY,
                source_id TEXT NOT NULL,
                backend TEXT NOT NULL,
                url TEXT NOT NULL,
                title TEXT NOT NULL,
                author TEXT NOT NULL DEFAULT '',
                artist TEXT NOT NULL DEFAULT '',
                description TEXT NOT NULL DEFAULT '',
                thumbnail_url TEXT NOT NULL DEFAULT '',
                status INTEGER NOT NULL DEFAULT 0,
                in_library INTEGER NOT NULL DEFAULT 0,
                reading_mode INTEGER NOT NULL DEFAULT 0,
                remote_id INTEGER,
                updated_at INTEGER NOT NULL DEFAULT (unixepoch())
            );
            CREATE INDEX IF NOT EXISTS idx_manga_library ON manga(in_library, updated_at DESC);

            CREATE TABLE IF NOT EXISTS chapters (
                id TEXT PRIMARY KEY,
                manga_id TEXT NOT NULL REFERENCES manga(id) ON DELETE CASCADE,
                url TEXT NOT NULL,
                name TEXT NOT NULL,
                chapter_number REAL NOT NULL DEFAULT 0,
                read INTEGER NOT NULL DEFAULT 0,
                last_page_read INTEGER NOT NULL DEFAULT 0,
                page_count INTEGER NOT NULL DEFAULT 0,
                remote_id INTEGER
            );
            CREATE INDEX IF NOT EXISTS idx_chapters_manga ON chapters(manga_id, chapter_number DESC);

            CREATE TABLE IF NOT EXISTS extension_repos (
                url TEXT PRIMARY KEY,
                name TEXT NOT NULL DEFAULT '',
                added_at INTEGER NOT NULL DEFAULT (unixepoch())
            );

            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS history (
                manga_id TEXT PRIMARY KEY REFERENCES manga(id) ON DELETE CASCADE,
                chapter_id TEXT NOT NULL,
                chapter_name TEXT NOT NULL,
                last_read_at INTEGER NOT NULL DEFAULT (unixepoch())
            );
            CREATE INDEX IF NOT EXISTS idx_history_time ON history(last_read_at DESC);",
        )?;
        Ok(())
    }

    pub fn upsert_manga(&self, manga: &Manga) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO manga (id, source_id, backend, url, title, author, artist, description, thumbnail_url, status, in_library, reading_mode, remote_id, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, unixepoch())
             ON CONFLICT(id) DO UPDATE SET
               source_id = excluded.source_id,
               backend = excluded.backend,
               url = excluded.url,
               title = excluded.title,
               author = excluded.author,
               artist = excluded.artist,
               description = excluded.description,
               thumbnail_url = excluded.thumbnail_url,
               status = excluded.status,
               in_library = MAX(manga.in_library, excluded.in_library),
               remote_id = COALESCE(excluded.remote_id, manga.remote_id),
               updated_at = unixepoch()",
            params![
                manga.id,
                manga.source_id,
                manga.backend.as_str(),
                manga.url,
                manga.title,
                manga.author,
                manga.artist,
                manga.description,
                manga.thumbnail_url,
                manga.status,
                i32::from(manga.in_library),
                manga.reading_mode.as_i32(),
                manga.remote_id,
            ],
        )?;
        Ok(())
    }

    pub fn set_manga_in_library(&self, manga_id: &str, in_library: bool) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE manga SET in_library = ?2, updated_at = unixepoch() WHERE id = ?1",
            params![manga_id, i32::from(in_library)],
        )?;
        Ok(())
    }

    pub fn set_manga_reading_mode(&self, manga_id: &str, mode: ReadingMode) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE manga SET reading_mode = ?2 WHERE id = ?1",
            params![manga_id, mode.as_i32()],
        )?;
        Ok(())
    }

    pub fn upsert_chapters(&self, chapters: &[Chapter]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO chapters (id, manga_id, url, name, chapter_number, read, last_page_read, page_count, remote_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(id) DO UPDATE SET
                   name = excluded.name,
                   chapter_number = excluded.chapter_number,
                   page_count = CASE WHEN excluded.page_count > 0 THEN excluded.page_count ELSE chapters.page_count END,
                   remote_id = COALESCE(excluded.remote_id, chapters.remote_id)",
            )?;
            for ch in chapters {
                stmt.execute(params![
                    ch.id,
                    ch.manga_id,
                    ch.url,
                    ch.name,
                    ch.chapter_number,
                    i32::from(ch.read),
                    ch.last_page_read,
                    ch.page_count,
                    ch.remote_id,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn update_chapter_progress(
        &self,
        chapter_id: &str,
        last_page_read: u32,
        read: bool,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE chapters SET last_page_read = ?2, read = MAX(read, ?3) WHERE id = ?1",
            params![chapter_id, last_page_read, i32::from(read)],
        )?;
        Ok(())
    }

    pub fn list_library_manga(&self) -> Result<Vec<Manga>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, source_id, backend, url, title, author, artist, description, thumbnail_url, status, in_library, reading_mode, remote_id
             FROM manga WHERE in_library = 1 ORDER BY updated_at DESC, title ASC",
        )?;
        let rows = stmt.query_map([], map_manga_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn list_local_manga(&self) -> Result<Vec<Manga>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, source_id, backend, url, title, author, artist, description, thumbnail_url, status, in_library, reading_mode, remote_id
             FROM manga WHERE backend = 'local' ORDER BY title ASC",
        )?;
        let rows = stmt.query_map([], map_manga_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_manga(&self, manga_id: &str) -> Result<Option<Manga>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, source_id, backend, url, title, author, artist, description, thumbnail_url, status, in_library, reading_mode, remote_id
             FROM manga WHERE id = ?1",
        )?;
        Ok(stmt.query_row(params![manga_id], map_manga_row).optional()?)
    }

    pub fn list_chapters(&self, manga_id: &str) -> Result<Vec<Chapter>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, manga_id, url, name, chapter_number, read, last_page_read, page_count, remote_id
             FROM chapters WHERE manga_id = ?1 ORDER BY chapter_number DESC, name DESC",
        )?;
        let rows = stmt.query_map(params![manga_id], |r| {
            Ok(Chapter {
                id: r.get(0)?,
                manga_id: r.get(1)?,
                url: r.get(2)?,
                name: r.get(3)?,
                chapter_number: r.get(4)?,
                read: r.get::<_, i32>(5)? != 0,
                last_page_read: r.get(6)?,
                page_count: r.get(7)?,
                remote_id: r.get(8)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn add_repo(&self, url: &str, name: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO extension_repos (url, name) VALUES (?1, ?2)
             ON CONFLICT(url) DO UPDATE SET name = excluded.name",
            params![url.trim(), name],
        )?;
        Ok(())
    }

    pub fn remove_repo(&self, url: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM extension_repos WHERE url = ?1", params![url])?;
        Ok(())
    }

    pub fn list_repos(&self) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT url, name FROM extension_repos ORDER BY added_at DESC")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn record_history(&self, manga_id: &str, chapter_id: &str, chapter_name: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO history (manga_id, chapter_id, chapter_name, last_read_at)
             VALUES (?1, ?2, ?3, unixepoch())
             ON CONFLICT(manga_id) DO UPDATE SET
               chapter_id = excluded.chapter_id,
               chapter_name = excluded.chapter_name,
               last_read_at = unixepoch()",
            params![manga_id, chapter_id, chapter_name],
        )?;
        Ok(())
    }

    pub fn list_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT h.manga_id, m.title, m.thumbnail_url, h.chapter_id, h.chapter_name, h.last_read_at
             FROM history h
             JOIN manga m ON m.id = h.manga_id
             ORDER BY h.last_read_at DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(HistoryEntry {
                manga_id: r.get(0)?,
                manga_title: r.get(1)?,
                thumbnail_url: r.get(2)?,
                chapter_id: r.get(3)?,
                chapter_name: r.get(4)?,
                last_read_at: r.get(5)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn delete_history_item(&self, manga_id: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM history WHERE manga_id = ?1", params![manga_id])?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM history", [])?;
        Ok(())
    }

    pub fn list_recent_updates(&self, limit: usize) -> Result<Vec<UpdateEntry>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT m.id, m.title, m.thumbnail_url, c.id, c.name, c.read
             FROM chapters c
             JOIN manga m ON m.id = c.manga_id
             WHERE m.in_library = 1
             ORDER BY m.updated_at DESC, c.chapter_number DESC
             LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(UpdateEntry {
                manga_id: r.get(0)?,
                manga_title: r.get(1)?,
                thumbnail_url: r.get(2)?,
                chapter_id: r.get(3)?,
                chapter_name: r.get(4)?,
                read: r.get::<_, i32>(5)? != 0,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn count_unread_chapters(&self, manga_id: &str) -> Result<u32> {
        let conn = self.conn.lock().unwrap();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM chapters WHERE manga_id = ?1 AND read = 0",
            params![manga_id],
            |r| r.get(0),
        )?;
        Ok(count.max(0) as u32)
    }
}

fn map_manga_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Manga> {
    let backend_str: String = r.get(2)?;
    Ok(Manga {
        id: r.get(0)?,
        source_id: r.get(1)?,
        backend: SourceBackend::parse(&backend_str),
        url: r.get(3)?,
        title: r.get(4)?,
        author: r.get(5)?,
        artist: r.get(6)?,
        description: r.get(7)?,
        thumbnail_url: r.get(8)?,
        status: r.get(9)?,
        in_library: r.get::<_, i32>(10)? != 0,
        reading_mode: ReadingMode::from_i32(r.get(11)?),
        remote_id: r.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_reads_library_manga_and_progress() {
        let db = AppDatabase::open_in_memory().unwrap();
        let manga = Manga {
            id: "m1".into(),
            source_id: "local".into(),
            backend: SourceBackend::Local,
            url: "C:/comics/m1.cbz".into(),
            title: "Test Comic".into(),
            author: "Author".into(),
            artist: String::new(),
            description: "Desc".into(),
            thumbnail_url: String::new(),
            status: 1,
            in_library: true,
            reading_mode: ReadingMode::Webtoon,
            remote_id: None,
        };
        db.upsert_manga(&manga).unwrap();
        db.upsert_chapters(&[Chapter {
            id: "c1".into(),
            manga_id: "m1".into(),
            url: "C:/comics/m1.cbz".into(),
            name: "Ch 1".into(),
            chapter_number: 1.0,
            read: false,
            last_page_read: 0,
            page_count: 12,
            remote_id: None,
        }])
        .unwrap();

        db.update_chapter_progress("c1", 7, false).unwrap();
        let chapters = db.list_chapters("m1").unwrap();
        assert_eq!(chapters[0].last_page_read, 7);
        assert!(!chapters[0].read);
        assert_eq!(db.list_library_manga().unwrap().len(), 1);
    }
}
