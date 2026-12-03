use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use prost::Message;
use std::io::Read;
use std::path::Path;

use crate::model::{Chapter, Manga, ReadingMode, SourceBackend};

/// Protobuf schema matching Mihon / Tachiyomi `.tachibk` backups.
#[derive(Clone, PartialEq, Message)]
pub struct Backup {
    #[prost(message, repeated, tag = "1")]
    pub backup_manga: Vec<BackupManga>,
    #[prost(message, repeated, tag = "2")]
    pub backup_categories: Vec<BackupCategory>,
    #[prost(message, repeated, tag = "101")]
    pub backup_sources: Vec<BackupSource>,
}

#[derive(Clone, PartialEq, Message)]
pub struct BackupManga {
    #[prost(int64, tag = "1")]
    pub source: i64,
    #[prost(string, tag = "2")]
    pub url: String,
    #[prost(string, tag = "3")]
    pub title: String,
    #[prost(string, tag = "4")]
    pub artist: String,
    #[prost(string, tag = "5")]
    pub author: String,
    #[prost(string, tag = "6")]
    pub description: String,
    #[prost(string, repeated, tag = "7")]
    pub genre: Vec<String>,
    #[prost(int32, tag = "8")]
    pub status: i32,
    #[prost(string, tag = "9")]
    pub thumbnail_url: String,
    #[prost(int64, tag = "13")]
    pub date_added: i64,
    #[prost(int32, tag = "14")]
    pub viewer: i32,
    #[prost(message, repeated, tag = "16")]
    pub chapters: Vec<BackupChapter>,
    #[prost(int64, repeated, tag = "17")]
    pub categories: Vec<i64>,
    #[prost(bool, tag = "100")]
    pub favorite: bool,
    #[prost(int32, tag = "101")]
    pub chapter_flags: i32,
}

#[derive(Clone, PartialEq, Message)]
pub struct BackupChapter {
    #[prost(string, tag = "1")]
    pub url: String,
    #[prost(string, tag = "2")]
    pub name: String,
    #[prost(int64, tag = "3")]
    pub date_upload: i64,
    #[prost(float, tag = "4")]
    pub chapter_number: f32,
    #[prost(bool, tag = "5")]
    pub read: bool,
    #[prost(bool, tag = "6")]
    pub bookmark: bool,
    #[prost(int64, tag = "7")]
    pub last_page_read: i64,
    #[prost(int64, tag = "8")]
    pub pages_left: i64,
    #[prost(int64, tag = "9")]
    pub date_fetch: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct BackupCategory {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(int64, tag = "2")]
    pub order: i64,
    #[prost(int64, tag = "100")]
    pub flags: i64,
}

#[derive(Clone, PartialEq, Message)]
pub struct BackupSource {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(int64, tag = "2")]
    pub source_id: i64,
}

/// Decoded Mihon backup summary ready for import into local storage.
#[derive(Debug, Clone)]
pub struct ImportedBackup {
    pub manga: Vec<Manga>,
    pub chapters: Vec<Chapter>,
    pub source_count: usize,
    pub category_count: usize,
}

/// Decode a `.tachibk` (gzipped or raw protobuf) byte buffer into domain models.
pub fn decode_tachibk_bytes(raw: &[u8], default_backend: SourceBackend) -> Result<ImportedBackup> {
    let proto_bytes = if raw.starts_with(&[0x1f, 0x8b]) {
        let mut decoder = GzDecoder::new(raw);
        let mut out = Vec::with_capacity(raw.len() * 2);
        decoder
            .read_to_end(&mut out)
            .context("Failed to gunzip .tachibk backup")?;
        out
    } else {
        raw.to_vec()
    };

    let backup = Backup::decode(proto_bytes.as_slice())
        .context("Failed to decode Mihon protobuf backup")?;

    let mut manga_list = Vec::with_capacity(backup.backup_manga.len());
    let mut chapter_list = Vec::new();

    for bm in &backup.backup_manga {
        let source_id = bm.source.to_string();
        let manga_id = format!("{}:{}", source_id, bm.url);
        let reading_mode = match bm.viewer {
            // Mihon Webtoon / Continuous vertical viewer flags
            4 | 5 => ReadingMode::Webtoon,
            1 | 3 => ReadingMode::MangaLtr,
            _ => ReadingMode::MangaRtl,
        };

        manga_list.push(Manga {
            id: manga_id.clone(),
            source_id,
            backend: if bm.source == 0 {
                SourceBackend::Local
            } else {
                default_backend
            },
            url: bm.url.clone(),
            title: if bm.title.is_empty() {
                bm.url.clone()
            } else {
                bm.title.clone()
            },
            author: bm.author.clone(),
            artist: bm.artist.clone(),
            description: bm.description.clone(),
            thumbnail_url: bm.thumbnail_url.clone(),
            status: bm.status,
            in_library: true,
            reading_mode,
            remote_id: None,
        });

        for bc in &bm.chapters {
            chapter_list.push(Chapter {
                id: format!("{}:{}", manga_id, bc.url),
                manga_id: manga_id.clone(),
                url: bc.url.clone(),
                name: bc.name.clone(),
                chapter_number: bc.chapter_number,
                read: bc.read,
                last_page_read: bc.last_page_read.max(0) as u32,
                page_count: 0,
                remote_id: None,
            });
        }
    }

    Ok(ImportedBackup {
        manga: manga_list,
        chapters: chapter_list,
        source_count: backup.backup_sources.len(),
        category_count: backup.backup_categories.len(),
    })
}

/// Read and decode a `.tachibk` file from disk.
pub fn decode_tachibk_file(path: &Path, default_backend: SourceBackend) -> Result<ImportedBackup> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("Failed to read backup file: {}", path.display()))?;
    decode_tachibk_bytes(&bytes, default_backend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn roundtrip_gzip_tachibk_backup() {
        let backup = Backup {
            backup_manga: vec![BackupManga {
                source: 123456,
                url: "/manga/solo-test".into(),
                title: "Solo Test".into(),
                author: "Tester".into(),
                chapters: vec![BackupChapter {
                    url: "/ch/1".into(),
                    name: "Chapter 1".into(),
                    chapter_number: 1.0,
                    read: true,
                    last_page_read: 5,
                    ..Default::default()
                }],
                viewer: 5,
                favorite: true,
                ..Default::default()
            }],
            backup_categories: vec![BackupCategory {
                name: "Action".into(),
                order: 0,
                flags: 0,
            }],
            backup_sources: vec![BackupSource {
                name: "Demo".into(),
                source_id: 123456,
            }],
        };

        let encoded = backup.encode_to_vec();
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&encoded).unwrap();
        let gz_bytes = gz.finish().unwrap();

        let imported = decode_tachibk_bytes(&gz_bytes, SourceBackend::Suwayomi).unwrap();
        assert_eq!(imported.manga.len(), 1);
        assert_eq!(imported.manga[0].title, "Solo Test");
        assert_eq!(imported.manga[0].reading_mode, ReadingMode::Webtoon);
        assert_eq!(imported.chapters.len(), 1);
        assert!(imported.chapters[0].read);
        assert_eq!(imported.chapters[0].last_page_read, 5);
    }
}
