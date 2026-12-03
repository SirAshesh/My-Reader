use serde::{Deserialize, Serialize};

/// Reading direction and layout mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReadingMode {
    MangaRtl,
    MangaLtr,
    #[default]
    Webtoon,
}

impl ReadingMode {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::MangaRtl => 0,
            Self::MangaLtr => 1,
            Self::Webtoon => 2,
        }
    }

    pub fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::MangaLtr,
            2 => Self::Webtoon,
            _ => Self::MangaRtl,
        }
    }
}

/// Origin backend for a manga or extension source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceBackend {
    Local,
    Suwayomi,
    AndroidDex,
}

impl SourceBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Suwayomi => "suwayomi",
            Self::AndroidDex => "android_dex",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "suwayomi" => Self::Suwayomi,
            "android_dex" => Self::AndroidDex,
            _ => Self::Local,
        }
    }
}

/// Manga / comic entry stored in library or fetched from a source.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manga {
    pub id: String,
    pub source_id: String,
    pub backend: SourceBackend,
    pub url: String,
    pub title: String,
    pub author: String,
    pub artist: String,
    pub description: String,
    pub thumbnail_url: String,
    pub status: i32,
    pub in_library: bool,
    pub reading_mode: ReadingMode,
    pub remote_id: Option<i64>,
}

/// Chapter / volume entry belonging to a manga.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chapter {
    pub id: String,
    pub manga_id: String,
    pub url: String,
    pub name: String,
    pub chapter_number: f32,
    pub read: bool,
    pub last_page_read: u32,
    pub page_count: u32,
    pub remote_id: Option<i64>,
}

/// A single page inside a chapter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    pub index: u32,
    pub image_url: String,
    /// Optional local archive entry path (for CBZ/ZIP) or filesystem path.
    pub local_path: Option<String>,
}

/// Page of manga results from search/popular/latest catalog queries.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MangaPage {
    pub items: Vec<Manga>,
    pub has_next_page: bool,
}

/// Source entry inside a Mihon `index.min.json` extension record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoSourceEntry {
    pub name: String,
    pub lang: String,
    pub id: String,
    #[serde(rename = "baseUrl", default)]
    pub base_url: String,
}

/// Extension item parsed from a Mihon `index.pb` or `index.min.json` repository.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoExtensionItem {
    pub name: String,
    pub pkg: String,
    pub apk: String,
    pub lang: String,
    pub code: i64,
    pub version: String,
    #[serde(default)]
    pub nsfw: i32,
    #[serde(default)]
    pub icon_url: String,
    #[serde(default)]
    pub jar_url: String,
    #[serde(default)]
    pub sources: Vec<RepoSourceEntry>,
}

/// Installed or cached extension metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionInfo {
    pub pkg_name: String,
    pub name: String,
    pub lang: String,
    pub version_name: String,
    pub version_code: i64,
    pub is_nsfw: bool,
    pub installed: bool,
    pub has_update: bool,
    pub apk_url: Option<String>,
    pub icon_url: Option<String>,
    pub source_ids: Vec<String>,
}

/// Source info exposed by an extension host (Suwayomi / Android DEX / Local).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub lang: String,
    pub backend: SourceBackend,
    pub icon_url: Option<String>,
    pub supports_latest: bool,
}

/// Compare strings with embedded numbers naturally (e.g. "page_2.jpg" < "page_10.jpg").
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ia = a.chars().peekable();
    let mut ib = b.chars().peekable();

    loop {
        match (ia.peek(), ib.peek()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&ca), Some(&cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(&c) = ia.peek() {
                    if c.is_ascii_digit() {
                        na.push(c);
                        ia.next();
                    } else {
                        break;
                    }
                }
                let mut nb = String::new();
                while let Some(&c) = ib.peek() {
                    if c.is_ascii_digit() {
                        nb.push(c);
                        ib.next();
                    } else {
                        break;
                    }
                }
                let va = na.trim_start_matches('0');
                let vb = nb.trim_start_matches('0');
                let cmp = va
                    .len()
                    .cmp(&vb.len())
                    .then_with(|| va.cmp(vb))
                    .then_with(|| na.len().cmp(&nb.len()));
                if cmp != std::cmp::Ordering::Equal {
                    return cmp;
                }
            }
            (Some(&ca), Some(&cb)) => {
                let la = ca.to_ascii_lowercase();
                let lb = cb.to_ascii_lowercase();
                if la != lb {
                    return la.cmp(&lb);
                }
                ia.next();
                ib.next();
            }
        }
    }
}
