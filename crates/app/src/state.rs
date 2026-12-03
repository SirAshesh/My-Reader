use anyhow::Result;
use myreader_core::{
    Chapter, Manga, Page, RepoExtensionItem, SourceBackend, local,
};
use myreader_ext_bridge::{ExtensionHost, SuwayomiBridge};
use myreader_storage::{AppDatabase, DecodedImage, ImageCache};
use reqwest::Client;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use tokio::runtime::Runtime;
use tokio::sync::Semaphore;

#[cfg(target_os = "android")]
use myreader_ext_bridge::android_jni::AndroidJniBridge;

/// Shared application state accessed by Slint callbacks and background Tokio tasks.
#[derive(Clone)]
pub struct AppState {
    pub rt: Arc<Runtime>,
    pub db: AppDatabase,
    pub cache: ImageCache,
    pub http: Client,
    pub suwayomi: SuwayomiBridge,
    pub data_dir: PathBuf,
    pub repo_items: Arc<Mutex<Vec<RepoExtensionItem>>>,
    pub repo_item_sources: Arc<Mutex<HashMap<String, String>>>,
    pub installed_pkgs: Arc<Mutex<Vec<String>>>,
    pub catalog_cache: Arc<Mutex<HashMap<String, Manga>>>,
    pub source_names: Arc<Mutex<HashMap<String, String>>>,
    pub catalog_search_gen: Arc<AtomicU64>,
    pub active_manga: Arc<Mutex<Option<Manga>>>,
    pub active_chapter: Arc<Mutex<Option<Chapter>>>,
    pub active_pages: Arc<Mutex<Vec<Page>>>,
    pub active_page_index: Arc<Mutex<usize>>,
    prefetch_sem: Arc<Semaphore>,
}

impl AppState {
    pub fn initialize(data_dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data_dir)?;
        let db = AppDatabase::open(&data_dir.join("library.db"))?;
        // 160 MB decoded RGBA8 RAM budget for instant page turns
        let cache = ImageCache::new(data_dir.join("cache"), 160 * 1024 * 1024)?;

        let http = Client::builder()
            .user_agent("My-Reader/0.1 (Mihon-Compatible Rust Reader)")
            .pool_max_idle_per_host(8)
            .build()?;

        let saved_url = db
            .get_setting("suwayomi_url")?
            .unwrap_or_else(|| "http://127.0.0.1:4567".to_string());
        let suwayomi = SuwayomiBridge::new(saved_url, http.clone());

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .build()?;

        Ok(Self {
            rt: Arc::new(rt),
            db,
            cache,
            http,
            suwayomi,
            data_dir,
            repo_items: Arc::new(Mutex::new(Vec::new())),
            repo_item_sources: Arc::new(Mutex::new(HashMap::new())),
            installed_pkgs: Arc::new(Mutex::new(Vec::new())),
            catalog_cache: Arc::new(Mutex::new(HashMap::new())),
            source_names: Arc::new(Mutex::new(HashMap::new())),
            catalog_search_gen: Arc::new(AtomicU64::new(0)),
            active_manga: Arc::new(Mutex::new(None)),
            active_chapter: Arc::new(Mutex::new(None)),
            active_pages: Arc::new(Mutex::new(Vec::new())),
            active_page_index: Arc::new(Mutex::new(0)),
            prefetch_sem: Arc::new(Semaphore::new(4)),
        })
    }

    pub fn host_for(&self, backend: SourceBackend) -> Arc<dyn ExtensionHost> {
        match backend {
            #[cfg(target_os = "android")]
            SourceBackend::AndroidDex => Arc::new(AndroidJniBridge),
            _ => Arc::new(self.suwayomi.clone()),
        }
    }

    pub fn default_remote_backend(&self) -> SourceBackend {
        #[cfg(target_os = "android")]
        {
            SourceBackend::AndroidDex
        }
        #[cfg(not(target_os = "android"))]
        {
            SourceBackend::Suwayomi
        }
    }

    /// Load & decode a thumbnail/icon URL (RAM LRU -> Disk cache -> HTTP) with bounded concurrency.
    pub async fn load_thumbnail(&self, url: &str) -> Result<DecodedImage> {
        let key = format!("thumb:{url}");
        if let Some(hit) = self.cache.get_decoded(&key) {
            return Ok(hit);
        }
        let _permit = self.prefetch_sem.acquire().await?;
        if let Some(hit) = self.cache.get_decoded(&key) {
            return Ok(hit);
        }
        let raw_bytes = if let Some(disk_hit) = self.cache.read_disk(&key).await {
            disk_hit
        } else {
            let bytes = self
                .http
                .get(url)
                .send()
                .await?
                .error_for_status()?
                .bytes()
                .await?
                .to_vec();
            self.cache.write_disk(&key, &bytes).await;
            bytes
        };
        self.cache.decode_and_cache(key, raw_bytes).await
    }

    /// Load & decode a single page (checking RAM LRU -> Disk cache -> Local CBZ / Remote Host).
    pub async fn load_decoded_page(
        &self,
        backend: SourceBackend,
        page: &Page,
    ) -> Result<DecodedImage> {
        let key = &page.image_url;
        if let Some(hit) = self.cache.get_decoded(key) {
            return Ok(hit);
        }

        let raw_bytes = if backend == SourceBackend::Local
            || page.image_url.starts_with("cbz://")
            || page.image_url.starts_with("localfile://")
        {
            let p = page.clone();
            tokio::task::spawn_blocking(move || local::read_local_page_bytes(&p)).await??
        } else if let Some(disk_hit) = self.cache.read_disk(key).await {
            disk_hit
        } else {
            let bytes = self
                .host_for(backend)
                .fetch_image_bytes(&page.image_url)
                .await?;
            self.cache.write_disk(key, &bytes).await;
            bytes
        };

        self.cache.decode_and_cache(key.clone(), raw_bytes).await
    }

    /// Prefetch surrounding pages concurrently in background without blocking UI.
    pub fn spawn_prefetch(&self, backend: SourceBackend, center: usize) {
        let pages = self.active_pages.lock().unwrap().clone();
        let mut indices = Vec::new();
        for offset in [1usize, 2, 3] {
            if center + offset < pages.len() {
                indices.push(center + offset);
            }
        }
        if center > 0 {
            indices.push(center - 1);
        }

        for idx in indices {
            let page = pages[idx].clone();
            let this = self.clone();
            self.rt.spawn(async move {
                if this.cache.get_decoded(&page.image_url).is_some() {
                    return;
                }
                let Ok(_permit) = this.prefetch_sem.acquire().await else {
                    return;
                };
                let _ = this.load_decoded_page(backend, &page).await;
            });
        }
    }
}
