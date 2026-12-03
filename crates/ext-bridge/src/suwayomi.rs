use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use myreader_core::{
    Chapter, ExtensionInfo, Manga, MangaPage, Page, ReadingMode, SourceBackend, SourceInfo,
};
use reqwest::{Client, multipart};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use tokio::process::{Child, Command};

use crate::{CatalogKind, ExtensionHost};

/// Client for Suwayomi-Server (GraphQL `/api/graphql` + REST `/api/v1`) running Mihon `.apk` extensions.
#[derive(Clone)]
pub struct SuwayomiBridge {
    base_url: Arc<Mutex<String>>,
    client: Client,
    sidecar: Arc<Mutex<Option<Child>>>,
}

impl SuwayomiBridge {
    pub fn new(base_url: impl Into<String>, client: Client) -> Self {
        Self {
            base_url: Arc::new(Mutex::new(base_url.into().trim_end_matches('/').to_string())),
            client,
            sidecar: Arc::new(Mutex::new(None)),
        }
    }

    pub fn set_base_url(&self, url: impl Into<String>) {
        let mut guard = self.base_url.lock().unwrap();
        *guard = url.into().trim_end_matches('/').to_string();
    }

    pub fn base_url(&self) -> String {
        self.base_url.lock().unwrap().clone()
    }

    /// Launch a local `Suwayomi-Server.jar` sidecar using the host `java` binary.
    pub fn start_local_sidecar(&self, jar_path: &Path, port: u16, data_dir: &Path) -> Result<()> {
        if !jar_path.exists() {
            return Err(anyhow!(
                "Suwayomi-Server JAR not found at {}",
                jar_path.display()
            ));
        }
        std::fs::create_dir_all(data_dir)?;
        let mut guard = self.sidecar.lock().unwrap();
        if let Some(child) = guard.as_mut()
            && child.try_wait()?.is_none()
        {
            return Ok(());
        }

        let mut cmd = Command::new("java");
        cmd.arg("-Xmx512m")
            .arg(format!("-Dsuwayomi.tachidesk.config.server.port={port}"))
            .arg(format!(
                "-Dsuwayomi.tachidesk.config.server.rootDir={}",
                data_dir.display()
            ))
            .arg("-jar")
            .arg(jar_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let child = cmd.spawn().context("Failed to start Java sidecar for Suwayomi")?;
        *guard = Some(child);
        self.set_base_url(format!("http://127.0.0.1:{port}"));
        Ok(())
    }

    pub fn stop_local_sidecar(&self) {
        let mut guard = self.sidecar.lock().unwrap();
        if let Some(mut child) = guard.take() {
            let _ = child.start_kill();
        }
    }

    pub fn is_sidecar_running(&self) -> bool {
        let mut guard = self.sidecar.lock().unwrap();
        matches!(guard.as_mut().and_then(|c| c.try_wait().ok().flatten()), None if guard.is_some())
    }

    /// Check if Suwayomi-Server is reachable and return its server string.
    pub async fn ping(&self) -> Result<String> {
        let query = "query { aboutServer { name version buildType } }";
        let data = self.graphql(query, json!({})).await?;
        let about = &data["aboutServer"];
        let name = about["name"].as_str().unwrap_or("Suwayomi-Server");
        let version = about["version"].as_str().unwrap_or("connected");
        Ok(format!("{name} {version}"))
    }

    /// Discover `Suwayomi-Server*.jar` in common bridge directories.
    pub fn find_sidecar_jar(bridge_dir: &Path) -> Option<PathBuf> {
        let entries = std::fs::read_dir(bridge_dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| {
                    let lower = n.to_ascii_lowercase();
                    lower.contains("suwayomi") && lower.ends_with(".jar")
                })
                .unwrap_or(false)
            {
                return Some(path);
            }
        }
        None
    }

    /// Check whether `java` is available in PATH.
    pub async fn has_java() -> bool {
        let mut cmd = Command::new("java");
        cmd.arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.status().await.map(|s| s.success()).unwrap_or(false)
    }

    /// Poll `ping()` until Suwayomi finishes booting or timeout expires.
    pub async fn wait_until_ready(&self, max_wait_secs: u64) -> Result<String> {
        let deadline = tokio::time::Instant::now()
            + std::time::Duration::from_secs(max_wait_secs);
        loop {
            if let Ok(info) = self.ping().await {
                return Ok(info);
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(anyhow!(
                    "Bridge masih memulai atau tidak merespons setelah {max_wait_secs} detik"
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(800)).await;
        }
    }

    /// Download the latest `Suwayomi-Server-*.jar` from GitHub Releases with progress callback.
    pub async fn download_latest_jar<F>(
        client: &Client,
        bridge_dir: &Path,
        on_progress: F,
    ) -> Result<PathBuf>
    where
        F: Fn(String) + Send + Sync,
    {
        tokio::fs::create_dir_all(bridge_dir).await?;
        if let Some(existing) = Self::find_sidecar_jar(bridge_dir) {
            return Ok(existing);
        }

        on_progress("Mengecek versi terbaru Suwayomi Bridge...".to_string());
        let release: Value = client
            .get("https://api.github.com/repos/Suwayomi/Suwayomi-Server/releases/latest")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .context("Gagal menghubungi GitHub untuk mengunduh Bridge")?
            .error_for_status()?
            .json()
            .await?;

        let assets = release["assets"]
            .as_array()
            .context("Format rilis GitHub tidak valid")?;
        let jar_asset = assets
            .iter()
            .find(|a| {
                a["name"]
                    .as_str()
                    .map(|n| n.ends_with(".jar"))
                    .unwrap_or(false)
            })
            .context("File Suwayomi-Server.jar tidak ditemukan di rilis terbaru")?;

        let name = jar_asset["name"]
            .as_str()
            .context("Nama aset JAR kosong")?;
        let dl_url = jar_asset["browser_download_url"]
            .as_str()
            .context("URL download JAR kosong")?;
        let total_size = jar_asset["size"].as_u64().unwrap_or(0);

        let dest = bridge_dir.join(name);
        let part_path = bridge_dir.join(format!("{name}.part"));

        let mut resp = client
            .get(dl_url)
            .send()
            .await
            .context("Gagal mulai mengunduh Suwayomi-Server.jar")?
            .error_for_status()?;

        let mut file = tokio::fs::File::create(&part_path).await?;
        let mut downloaded: u64 = 0;
        let mut last_pct: u64 = 999;

        use tokio::io::AsyncWriteExt;
        while let Some(chunk) = resp.chunk().await? {
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;
            if total_size > 0 {
                let pct = (downloaded * 100) / total_size;
                if pct != last_pct && (pct % 2 == 0 || pct == 100) {
                    last_pct = pct;
                    let mb_done = downloaded as f64 / (1024.0 * 1024.0);
                    let mb_total = total_size as f64 / (1024.0 * 1024.0);
                    on_progress(format!(
                        "Mengunduh Bridge: {pct}% ({mb_done:.1} / {mb_total:.1} MB)..."
                    ));
                }
            }
        }
        file.flush().await?;
        drop(file);
        tokio::fs::rename(&part_path, &dest).await?;
        Ok(dest)
    }

    async fn graphql(&self, query: &str, variables: Value) -> Result<Value> {
        let url = format!("{}/api/graphql", self.base_url());
        let resp = self
            .client
            .post(&url)
            .json(&json!({ "query": query, "variables": variables }))
            .send()
            .await
            .with_context(|| format!("Failed to reach Suwayomi at {url}"))?
            .error_for_status()?;

        let body: Value = resp.json().await?;
        if let Some(errors) = body.get("errors").and_then(|e| e.as_array())
            && !errors.is_empty()
        {
            return Err(anyhow!("Suwayomi GraphQL error: {}", errors[0]));
        }
        Ok(body["data"].clone())
    }

    fn absolutize_url(&self, raw: &str) -> String {
        if raw.is_empty() || raw.starts_with("http://") || raw.starts_with("https://") {
            raw.to_string()
        } else {
            format!("{}{}", self.base_url(), raw)
        }
    }
}

impl Drop for SuwayomiBridge {
    fn drop(&mut self) {
        if Arc::strong_count(&self.sidecar) == 1 {
            self.stop_local_sidecar();
        }
    }
}

#[async_trait]
impl ExtensionHost for SuwayomiBridge {
    async fn list_extensions(&self) -> Result<Vec<ExtensionInfo>> {
        let query = r#"
            query {
                extensions {
                    nodes {
                        pkgName
                        name
                        lang
                        versionName
                        versionCode
                        isNsfw
                        isInstalled
                        hasUpdate
                        iconUrl
                    }
                }
            }
        "#;
        let data = self.graphql(query, json!({})).await?;
        let nodes = data["extensions"]["nodes"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        Ok(nodes
            .into_iter()
            .map(|n| ExtensionInfo {
                pkg_name: n["pkgName"].as_str().unwrap_or_default().to_string(),
                name: n["name"].as_str().unwrap_or_default().to_string(),
                lang: n["lang"].as_str().unwrap_or("en").to_string(),
                version_name: n["versionName"].as_str().unwrap_or_default().to_string(),
                version_code: n["versionCode"].as_i64().unwrap_or(0),
                is_nsfw: n["isNsfw"].as_bool().unwrap_or(false),
                installed: n["isInstalled"].as_bool().unwrap_or(false),
                has_update: n["hasUpdate"].as_bool().unwrap_or(false),
                apk_url: None,
                icon_url: n["iconUrl"].as_str().map(|s| self.absolutize_url(s)),
                source_ids: Vec::new(),
            })
            .collect())
    }

    async fn install_apk_bytes(&self, filename: &str, apk_bytes: Vec<u8>) -> Result<()> {
        let url = format!("{}/api/v1/extension/install", self.base_url());
        let base_name = filename
            .rsplit(['/', '\\'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or("extension.apk")
            .to_string();
        let part = multipart::Part::bytes(apk_bytes)
            .file_name(base_name)
            .mime_str("application/vnd.android.package-archive")?;
        let form = multipart::Form::new().part("file", part);

        let resp = self
            .client
            .post(&url)
            .multipart(form)
            .send()
            .await
            .with_context(|| format!("Failed to upload APK to Suwayomi: {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Suwayomi install HTTP {status}: {body}"));
        }
        Ok(())
    }

    async fn uninstall_extension(&self, pkg_name: &str) -> Result<()> {
        let url = format!("{}/api/v1/extension/uninstall/{pkg_name}", self.base_url());
        self.client.get(&url).send().await?.error_for_status()?;
        Ok(())
    }

    async fn list_sources(&self) -> Result<Vec<SourceInfo>> {
        let query = r#"
            query {
                sources {
                    nodes {
                        id
                        name
                        lang
                        iconUrl
                        supportsLatest
                    }
                }
            }
        "#;
        let data = self.graphql(query, json!({})).await?;
        let nodes = data["sources"]["nodes"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        Ok(nodes
            .into_iter()
            .map(|s| SourceInfo {
                id: s["id"].as_str().unwrap_or_default().to_string(),
                name: s["name"].as_str().unwrap_or_default().to_string(),
                lang: s["lang"].as_str().unwrap_or("en").to_string(),
                backend: SourceBackend::Suwayomi,
                icon_url: s["iconUrl"].as_str().map(|u| self.absolutize_url(u)),
                supports_latest: s["supportsLatest"].as_bool().unwrap_or(false),
            })
            .collect())
    }

    async fn fetch_catalog(
        &self,
        source_id: &str,
        kind: CatalogKind,
        query_text: Option<&str>,
        page: u32,
    ) -> Result<MangaPage> {
        let gql_type = match kind {
            CatalogKind::Popular => "POPULAR",
            CatalogKind::Latest => "LATEST",
            CatalogKind::Search => "SEARCH",
        };
        let mutation = r#"
            mutation FetchSourceManga($input: FetchSourceMangaInput!) {
                fetchSourceManga(input: $input) {
                    hasNextPage
                    mangas {
                        id
                        title
                        thumbnailUrl
                        url
                        sourceId
                        inLibrary
                        author
                        artist
                        description
                        status
                    }
                }
            }
        "#;
        let vars = json!({
            "input": {
                "source": source_id,
                "type": gql_type,
                "page": page.max(1),
                "query": query_text,
            }
        });
        let data = self.graphql(mutation, vars).await?;
        let payload = &data["fetchSourceManga"];
        let has_next_page = payload["hasNextPage"].as_bool().unwrap_or(false);
        let items = payload["mangas"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|m| parse_suwayomi_manga(self, &m))
            .collect();

        Ok(MangaPage {
            items,
            has_next_page,
        })
    }

    async fn fetch_manga_and_chapters(
        &self,
        manga: &Manga,
    ) -> Result<(Manga, Vec<Chapter>)> {
        let remote_id = manga
            .remote_id
            .context("Suwayomi manga is missing remote_id")?;

        let manga_mut = r#"
            mutation FetchManga($input: FetchMangaInput!) {
                fetchManga(input: $input) {
                    manga {
                        id
                        title
                        thumbnailUrl
                        url
                        sourceId
                        inLibrary
                        author
                        artist
                        description
                        status
                    }
                }
            }
        "#;
        let m_data = self
            .graphql(manga_mut, json!({ "input": { "id": remote_id } }))
            .await?;
        let updated_manga = parse_suwayomi_manga(self, &m_data["fetchManga"]["manga"]);

        let ch_mut = r#"
            mutation FetchChapters($input: FetchChaptersInput!) {
                fetchChapters(input: $input) {
                    chapters {
                        id
                        name
                        url
                        chapterNumber
                        isRead
                        lastPageRead
                        pageCount
                    }
                }
            }
        "#;
        let c_data = self
            .graphql(ch_mut, json!({ "input": { "mangaId": remote_id } }))
            .await?;
        let chapters = c_data["fetchChapters"]["chapters"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|c| {
                let ch_remote = c["id"].as_i64();
                let url = c["url"].as_str().unwrap_or_default().to_string();
                Chapter {
                    id: format!("{}:{}", updated_manga.id, url),
                    manga_id: updated_manga.id.clone(),
                    url,
                    name: c["name"].as_str().unwrap_or("Chapter").to_string(),
                    chapter_number: c["chapterNumber"].as_f64().unwrap_or(0.0) as f32,
                    read: c["isRead"].as_bool().unwrap_or(false),
                    last_page_read: c["lastPageRead"].as_u64().unwrap_or(0) as u32,
                    page_count: c["pageCount"].as_u64().unwrap_or(0) as u32,
                    remote_id: ch_remote,
                }
            })
            .collect();

        Ok((updated_manga, chapters))
    }

    async fn fetch_pages(&self, chapter: &Chapter) -> Result<Vec<Page>> {
        let remote_id = chapter
            .remote_id
            .context("Suwayomi chapter is missing remote_id")?;
        let mutation = r#"
            mutation FetchChapterPages($input: FetchChapterPagesInput!) {
                fetchChapterPages(input: $input) {
                    pages
                }
            }
        "#;
        let data = self
            .graphql(mutation, json!({ "input": { "chapterId": remote_id } }))
            .await?;
        let pages = data["fetchChapterPages"]["pages"]
            .as_array()
            .cloned()
            .unwrap_or_default();

        Ok(pages
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| {
                v.as_str().map(|raw| Page {
                    index: i as u32,
                    image_url: self.absolutize_url(raw),
                    local_path: None,
                })
            })
            .collect())
    }

    async fn fetch_image_bytes(&self, image_url: &str) -> Result<Vec<u8>> {
        let full = self.absolutize_url(image_url);
        let bytes = self
            .client
            .get(&full)
            .send()
            .await?
            .error_for_status()?
            .bytes()
            .await?;
        Ok(bytes.to_vec())
    }
}

fn parse_suwayomi_manga(bridge: &SuwayomiBridge, m: &Value) -> Manga {
    let source_id = m["sourceId"].as_str().unwrap_or_default().to_string();
    let url = m["url"].as_str().unwrap_or_default().to_string();
    let remote_id = m["id"].as_i64();
    let id = if source_id.is_empty() && url.is_empty() {
        format!("suwayomi:{}", remote_id.unwrap_or(0))
    } else {
        format!("{source_id}:{url}")
    };

    Manga {
        id,
        source_id,
        backend: SourceBackend::Suwayomi,
        url,
        title: m["title"].as_str().unwrap_or("Untitled").to_string(),
        author: m["author"].as_str().unwrap_or_default().to_string(),
        artist: m["artist"].as_str().unwrap_or_default().to_string(),
        description: m["description"].as_str().unwrap_or_default().to_string(),
        thumbnail_url: m["thumbnailUrl"]
            .as_str()
            .map(|u| bridge.absolutize_url(u))
            .unwrap_or_default(),
        status: match m["status"].as_str() {
            Some("ONGOING") => 1,
            Some("COMPLETED") => 2,
            _ => 0,
        },
        in_library: m["inLibrary"].as_bool().unwrap_or(false),
        reading_mode: ReadingMode::Webtoon,
        remote_id,
    }
}
