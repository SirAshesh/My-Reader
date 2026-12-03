use anyhow::{Context, Result};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::model::{Chapter, Manga, Page, ReadingMode, SourceBackend, natural_cmp};

const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "avif"];

fn is_image_name(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|ext| IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

fn is_archive_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .map(|ext| matches!(ext.to_ascii_lowercase().as_str(), "cbz" | "zip"))
            .unwrap_or(false)
}

fn path_id(path: &Path) -> String {
    format!("local:{}", path.to_string_lossy().replace('\\', "/"))
}

/// Scan a root folder for local comics.
/// Supports:
/// 1. Direct `.cbz`/`.zip` files inside `root` (each file = 1 manga with 1 chapter)
/// 2. Manga subdirectories containing `.cbz`/`.zip` chapters, image subfolders, or direct images.
pub fn scan_local_library(root: &Path) -> Result<Vec<(Manga, Vec<Chapter>)>> {
    if !root.exists() {
        return Ok(Vec::new());
    }

    let mut entries: Vec<PathBuf> = std::fs::read_dir(root)
        .with_context(|| format!("Failed to scan directory: {}", root.display()))?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    entries.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));

    let mut results = Vec::new();

    for entry in entries {
        if is_archive_file(&entry) {
            let title = entry
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Comic")
                .to_string();
            let manga_id = path_id(&entry);
            let page_count = count_archive_images(&entry).unwrap_or(0);
            let manga = Manga {
                id: manga_id.clone(),
                source_id: "local".into(),
                backend: SourceBackend::Local,
                url: entry.to_string_lossy().into_owned(),
                title: title.clone(),
                author: "Local Archive".into(),
                artist: String::new(),
                description: format!("Local CBZ/ZIP archive at {}", entry.display()),
                thumbnail_url: String::new(),
                status: 1,
                in_library: true,
                reading_mode: ReadingMode::Webtoon,
                remote_id: None,
            };
            let chapter = Chapter {
                id: format!("{manga_id}#ch1"),
                manga_id,
                url: entry.to_string_lossy().into_owned(),
                name: title,
                chapter_number: 1.0,
                read: false,
                last_page_read: 0,
                page_count,
                remote_id: None,
            };
            results.push((manga, vec![chapter]));
        } else if entry.is_dir() {
            let title = entry
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Comic")
                .to_string();
            let manga_id = path_id(&entry);
            let chapters = scan_local_chapters(&manga_id, &entry)?;
            if chapters.is_empty() {
                continue;
            }
            let manga = Manga {
                id: manga_id,
                source_id: "local".into(),
                backend: SourceBackend::Local,
                url: entry.to_string_lossy().into_owned(),
                title,
                author: "Local Folder".into(),
                artist: String::new(),
                description: format!("Local comic folder at {}", entry.display()),
                thumbnail_url: String::new(),
                status: 1,
                in_library: true,
                reading_mode: ReadingMode::Webtoon,
                remote_id: None,
            };
            results.push((manga, chapters));
        }
    }

    Ok(results)
}

fn scan_local_chapters(manga_id: &str, dir: &Path) -> Result<Vec<Chapter>> {
    let mut sub_entries: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .collect();
    sub_entries.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));

    let mut chapters = Vec::new();
    let mut direct_images = 0u32;

    for sub in &sub_entries {
        if is_archive_file(sub) {
            let name = sub
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Chapter")
                .to_string();
            let idx = (chapters.len() + 1) as f32;
            chapters.push(Chapter {
                id: format!("{}#{}", manga_id, sub.to_string_lossy()),
                manga_id: manga_id.to_string(),
                url: sub.to_string_lossy().into_owned(),
                name,
                chapter_number: idx,
                read: false,
                last_page_read: 0,
                page_count: count_archive_images(sub).unwrap_or(0),
                remote_id: None,
            });
        } else if sub.is_dir() {
            let count = count_dir_images(sub);
            if count > 0 {
                let name = sub
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Chapter")
                    .to_string();
                let idx = (chapters.len() + 1) as f32;
                chapters.push(Chapter {
                    id: format!("{}#{}", manga_id, sub.to_string_lossy()),
                    manga_id: manga_id.to_string(),
                    url: sub.to_string_lossy().into_owned(),
                    name,
                    chapter_number: idx,
                    read: false,
                    last_page_read: 0,
                    page_count: count,
                    remote_id: None,
                });
            }
        } else if sub
            .file_name()
            .and_then(|s| s.to_str())
            .map(is_image_name)
            .unwrap_or(false)
        {
            direct_images += 1;
        }
    }

    if chapters.is_empty() && direct_images > 0 {
        chapters.push(Chapter {
            id: format!("{}#root", manga_id),
            manga_id: manga_id.to_string(),
            url: dir.to_string_lossy().into_owned(),
            name: "Chapter 1".into(),
            chapter_number: 1.0,
            read: false,
            last_page_read: 0,
            page_count: direct_images,
            remote_id: None,
        });
    }

    Ok(chapters)
}

fn count_dir_images(dir: &Path) -> u32 {
    std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| {
                    e.path().is_file()
                        && e.file_name().to_str().map(is_image_name).unwrap_or(false)
                })
                .count() as u32
        })
        .unwrap_or(0)
}

fn count_archive_images(archive_path: &Path) -> Result<u32> {
    let file = File::open(archive_path)?;
    let archive = zip::ZipArchive::new(file)?;
    let count = archive
        .file_names()
        .filter(|name| !name.ends_with('/') && is_image_name(name))
        .count() as u32;
    Ok(count)
}

/// List sorted pages inside a local `.cbz`/`.zip` archive or image folder.
pub fn list_local_pages(chapter_path: &Path) -> Result<Vec<Page>> {
    if chapter_path.is_dir() {
        let mut imgs: Vec<PathBuf> = std::fs::read_dir(chapter_path)
            .with_context(|| format!("Failed to read folder: {}", chapter_path.display()))?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(is_image_name)
                        .unwrap_or(false)
            })
            .collect();
        imgs.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));

        return Ok(imgs
            .into_iter()
            .enumerate()
            .map(|(i, p)| Page {
                index: i as u32,
                image_url: format!("localfile://{}", p.to_string_lossy()),
                local_path: Some(p.to_string_lossy().into_owned()),
            })
            .collect());
    }

    let file = File::open(chapter_path)
        .with_context(|| format!("Failed to open archive: {}", chapter_path.display()))?;
    let archive = zip::ZipArchive::new(file)?;
    let mut names: Vec<String> = archive
        .file_names()
        .filter(|name| !name.ends_with('/') && is_image_name(name))
        .map(|s| s.to_string())
        .collect();
    names.sort_by(|a, b| natural_cmp(a, b));

    let archive_str = chapter_path.to_string_lossy().into_owned();
    Ok(names
        .into_iter()
        .enumerate()
        .map(|(i, entry_name)| Page {
            index: i as u32,
            image_url: format!("cbz://{archive_str}::{entry_name}"),
            local_path: Some(entry_name),
        })
        .collect())
}

/// Read raw image bytes for a local page (`localfile://` or `cbz://archive::entry`).
pub fn read_local_page_bytes(page: &Page) -> Result<Vec<u8>> {
    if let Some(archive_and_entry) = page.image_url.strip_prefix("cbz://") {
        let (archive_path, entry_name) = archive_and_entry
            .split_once("::")
            .context("Malformed cbz:// page URL")?;
        let file = File::open(archive_path)?;
        let mut archive = zip::ZipArchive::new(file)?;
        let mut entry = archive
            .by_name(entry_name)
            .with_context(|| format!("Missing CBZ entry: {entry_name}"))?;
        let mut buf = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut buf)?;
        return Ok(buf);
    }

    let fs_path = page
        .local_path
        .as_deref()
        .or_else(|| page.image_url.strip_prefix("localfile://"))
        .context("Missing local page path")?;
    Ok(std::fs::read(fs_path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_and_sorts_cbz_pages_naturally() {
        let dir = std::env::temp_dir().join("myreader_cbz_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cbz = dir.join("test_comic.cbz");

        {
            let f = File::create(&cbz).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("page_10.png", opts).unwrap();
            zw.write_all(b"PNG10").unwrap();
            zw.start_file("page_2.png", opts).unwrap();
            zw.write_all(b"PNG2").unwrap();
            zw.start_file("notes.txt", opts).unwrap();
            zw.write_all(b"ignore").unwrap();
            zw.finish().unwrap();
        }

        let scanned = scan_local_library(&dir).unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].1[0].page_count, 2);

        let pages = list_local_pages(&cbz).unwrap();
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].local_path.as_deref(), Some("page_2.png"));
        assert_eq!(pages[1].local_path.as_deref(), Some("page_10.png"));

        let b0 = read_local_page_bytes(&pages[0]).unwrap();
        assert_eq!(b0, b"PNG2");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
