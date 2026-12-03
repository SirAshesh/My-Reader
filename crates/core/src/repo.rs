use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use prost::Message;
use reqwest::Client;
use std::io::Read;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;

use crate::model::{RepoExtensionItem, RepoSourceEntry};

#[derive(Clone, PartialEq, Message)]
struct PbRepo {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(message, optional, tag = "101")]
    extensions: Option<PbExtensionList>,
}

#[derive(Clone, PartialEq, Message)]
struct PbExtensionList {
    #[prost(message, repeated, tag = "1")]
    items: Vec<PbExtension>,
}

#[derive(Clone, PartialEq, Message)]
struct PbExtension {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(string, tag = "2")]
    pkg: String,
    #[prost(message, optional, tag = "3")]
    files: Option<PbExtensionFiles>,
    #[prost(string, tag = "4")]
    lib_version: String,
    #[prost(int64, tag = "5")]
    code: i64,
    #[prost(string, tag = "6")]
    version: String,
    #[prost(int32, tag = "7")]
    rating: i32,
    #[prost(message, repeated, tag = "8")]
    sources: Vec<PbSource>,
}

#[derive(Clone, PartialEq, Message)]
struct PbExtensionFiles {
    #[prost(string, tag = "1")]
    apk_url: String,
    #[prost(string, tag = "2")]
    icon_url: String,
    #[prost(string, tag = "501")]
    jar_url: String,
}

#[derive(Clone, PartialEq, Message)]
struct PbSource {
    #[prost(int64, tag = "1")]
    id: i64,
    #[prost(string, tag = "2")]
    name: String,
    #[prost(string, tag = "3")]
    lang: String,
    #[prost(string, tag = "4")]
    base_url: String,
}

/// Derive base repository root from an `index.pb`, `index.min.json`, or `index.json` URL.
pub fn repo_base_url(repo_url: &str) -> String {
    let trimmed = repo_url.trim().trim_end_matches('/');
    for suffix in ["/index.pb", "/index.min.json", "/index.json"] {
        if let Some(base) = trimmed.strip_suffix(suffix) {
            return base.to_string();
        }
    }
    trimmed.to_string()
}

/// Build the full `.apk` download URL for an item in a Mihon extension repository.
pub fn extension_apk_url(repo_url: &str, apk_or_url: &str) -> String {
    let trimmed = apk_or_url.trim();
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return trimmed.to_string();
    }
    let base = repo_base_url(repo_url);
    let clean_apk = trimmed.trim_start_matches('/');
    format!("{base}/apk/{clean_apk}")
}

/// Build the icon URL for a Mihon extension package.
pub fn extension_icon_url(repo_url: &str, pkg: &str) -> String {
    let base = repo_base_url(repo_url);
    format!("{base}/icon/{pkg}.png")
}

/// Decode either Mihon `index.pb` (gzipped/raw Protobuf) or legacy `index.min.json`.
pub fn decode_repo_bytes(bytes: &[u8]) -> Result<Vec<RepoExtensionItem>> {
    let decompressed = if bytes.starts_with(&[0x1f, 0x8b]) {
        let mut gz = GzDecoder::new(bytes);
        let mut out = Vec::with_capacity(bytes.len() * 4);
        gz.read_to_end(&mut out)
            .context("Failed to gunzip Mihon index.pb")?;
        out
    } else {
        bytes.to_vec()
    };

    let trimmed = decompressed
        .iter()
        .copied()
        .find(|b| !b.is_ascii_whitespace());
    if trimmed == Some(b'[') {
        let items: Vec<RepoExtensionItem> = serde_json::from_slice(&decompressed)
            .context("Invalid Mihon index.min.json format")?;
        return Ok(items);
    }

    let pb_repo = PbRepo::decode(decompressed.as_slice())
        .context("Failed to decode Mihon index.pb protobuf")?;
    let pb_items = pb_repo.extensions.map(|l| l.items).unwrap_or_default();

    Ok(pb_items
        .into_iter()
        .map(|ext| {
            let files = ext.files.unwrap_or(PbExtensionFiles {
                apk_url: String::new(),
                icon_url: String::new(),
                jar_url: String::new(),
            });
            let sources: Vec<RepoSourceEntry> = ext
                .sources
                .into_iter()
                .map(|s| RepoSourceEntry {
                    name: s.name,
                    lang: s.lang,
                    id: s.id.to_string(),
                    base_url: s.base_url,
                })
                .collect();
            let lang = sources
                .first()
                .map(|s| s.lang.clone())
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| "all".to_string());

            RepoExtensionItem {
                name: ext.name,
                pkg: ext.pkg,
                apk: files.apk_url,
                lang,
                code: ext.code,
                version: ext.version,
                nsfw: if ext.rating >= 3 { 1 } else { 0 },
                icon_url: files.icon_url,
                jar_url: files.jar_url,
                sources,
            }
        })
        .collect())
}

/// Fetch and parse a Mihon-compatible `index.pb` or `index.min.json` repository.
pub async fn fetch_repo_index(client: &Client, repo_url: &str) -> Result<Vec<RepoExtensionItem>> {
    let trimmed = repo_url.trim();
    let url = if trimmed.ends_with(".pb") || trimmed.ends_with(".json") {
        trimmed.to_string()
    } else {
        format!("{}/index.pb", trimmed.trim_end_matches('/'))
    };

    let bytes = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("Failed to request repository index: {url}"))?
        .error_for_status()
        .with_context(|| format!("Repository returned HTTP error: {url}"))?
        .bytes()
        .await?;

    decode_repo_bytes(&bytes)
        .with_context(|| format!("Invalid Mihon repository payload at {url}"))
}

/// Download a Mihon extension `.apk` into `target_dir` and return its local path.
pub async fn download_extension_apk(
    client: &Client,
    repo_url: &str,
    apk_or_url: &str,
    target_dir: &Path,
) -> Result<PathBuf> {
    tokio::fs::create_dir_all(target_dir).await?;
    let url = extension_apk_url(repo_url, apk_or_url);
    let safe_name = url
        .split('/')
        .next_back()
        .filter(|s| !s.is_empty())
        .context("Invalid APK filename")?;
    let dest = target_dir.join(safe_name);

    let resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("Failed to download extension APK: {url}"))?
        .error_for_status()
        .with_context(|| format!("HTTP error downloading APK: {url}"))?;

    let bytes = resp.bytes().await?;
    let mut file = tokio::fs::File::create(&dest).await?;
    file.write_all(&bytes).await?;
    file.flush().await?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    #[test]
    fn resolves_apk_and_icon_urls() {
        let repo = "https://example.org/repo/index.min.json";
        assert_eq!(
            extension_apk_url(repo, "tachiyomi-en.test-v1.4.0.apk"),
            "https://example.org/repo/apk/tachiyomi-en.test-v1.4.0.apk"
        );
        assert_eq!(
            extension_apk_url(
                "https://raw.githubusercontent.com/keiyoushi/extensions/repo/index.pb",
                "https://github.com/keiyoushi/extensions/releases/download/abc/test.apk"
            ),
            "https://github.com/keiyoushi/extensions/releases/download/abc/test.apk"
        );
        assert_eq!(
            extension_icon_url(repo, "eu.kanade.tachiyomi.extension.en.test"),
            "https://example.org/repo/icon/eu.kanade.tachiyomi.extension.en.test.png"
        );
    }

    #[test]
    fn parses_sample_index_min_json() {
        let json = br#"[
            {
                "name": "Tachiyomi: Demo",
                "pkg": "eu.kanade.tachiyomi.extension.en.demo",
                "apk": "tachiyomi-en.demo-v1.4.10.apk",
                "lang": "en",
                "code": 10,
                "version": "1.4.10",
                "nsfw": 0,
                "sources": [{"name": "Demo", "lang": "en", "id": "12345", "baseUrl": "https://demo.invalid"}]
            }
        ]"#;
        let parsed = decode_repo_bytes(json).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].pkg, "eu.kanade.tachiyomi.extension.en.demo");
        assert_eq!(parsed[0].sources[0].id, "12345");
    }

    #[test]
    fn parses_gzipped_index_pb() {
        let pb = PbRepo {
            name: "Keiyoushi".into(),
            extensions: Some(PbExtensionList {
                items: vec![PbExtension {
                    name: "Comikey".into(),
                    pkg: "eu.kanade.tachiyomi.extension.all.comikey".into(),
                    files: Some(PbExtensionFiles {
                        apk_url: "https://github.com/keiyoushi/extensions/releases/download/1/comikey.apk".into(),
                        icon_url: "https://cdn.example/icon.png".into(),
                        jar_url: "https://github.com/keiyoushi/extensions/releases/download/1/comikey.jar".into(),
                    }),
                    lib_version: "1.6".into(),
                    code: 106015,
                    version: "1.6.15".into(),
                    rating: 1,
                    sources: vec![PbSource {
                        id: 2769857481066602061,
                        name: "Comikey".into(),
                        lang: "en".into(),
                        base_url: "https://comikey.com".into(),
                    }],
                }],
            }),
        };
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(&pb.encode_to_vec()).unwrap();
        let gz_bytes = gz.finish().unwrap();

        let parsed = decode_repo_bytes(&gz_bytes).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Comikey");
        assert_eq!(parsed[0].lang, "en");
        assert!(parsed[0].apk.ends_with("comikey.apk"));
    }
}
