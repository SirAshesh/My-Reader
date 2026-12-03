use anyhow::Result;
use lru::LruCache;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Decoded RGBA8 image buffer ready for zero-copy upload to Slint's pixel buffer.
#[derive(Clone, Debug)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

impl DecodedImage {
    pub fn byte_len(&self) -> usize {
        self.rgba.len()
    }
}

struct MemoryCacheState {
    entries: LruCache<String, DecodedImage>,
    current_bytes: usize,
    max_bytes: usize,
}

/// Thread-safe, memory-bounded LRU image cache + optional persistent disk cache.
#[derive(Clone)]
pub struct ImageCache {
    mem: Arc<Mutex<MemoryCacheState>>,
    disk_dir: PathBuf,
}

impl ImageCache {
    /// Create an `ImageCache` with a strict RAM budget (in bytes) and disk directory.
    pub fn new(disk_dir: PathBuf, max_ram_bytes: usize) -> Result<Self> {
        std::fs::create_dir_all(&disk_dir)?;
        Ok(Self {
            mem: Arc::new(Mutex::new(MemoryCacheState {
                entries: LruCache::new(NonZeroUsize::new(256).unwrap()),
                current_bytes: 0,
                max_bytes: max_ram_bytes.max(16 * 1024 * 1024),
            })),
            disk_dir,
        })
    }

    pub fn get_decoded(&self, key: &str) -> Option<DecodedImage> {
        let mut guard = self.mem.lock().unwrap();
        guard.entries.get(key).cloned()
    }

    pub fn put_decoded(&self, key: String, img: DecodedImage) {
        let cost = img.byte_len();
        let mut guard = self.mem.lock().unwrap();
        if cost > guard.max_bytes {
            return;
        }
        if let Some(prev) = guard.entries.pop(&key) {
            guard.current_bytes = guard.current_bytes.saturating_sub(prev.byte_len());
        }
        while guard.current_bytes + cost > guard.max_bytes {
            if let Some((_, evicted)) = guard.entries.pop_lru() {
                guard.current_bytes = guard.current_bytes.saturating_sub(evicted.byte_len());
            } else {
                break;
            }
        }
        guard.current_bytes += cost;
        guard.entries.put(key, img);
    }

    /// Read raw encoded image bytes from disk cache if present.
    pub async fn read_disk(&self, key: &str) -> Option<Vec<u8>> {
        let path = self.disk_path(key);
        tokio::fs::read(path).await.ok()
    }

    /// Persist raw encoded image bytes to disk cache asynchronously.
    pub async fn write_disk(&self, key: &str, bytes: &[u8]) {
        let path = self.disk_path(key);
        let _ = tokio::fs::write(path, bytes).await;
    }

    /// Decode encoded bytes into RGBA8 on a blocking worker thread and store in LRU cache.
    pub async fn decode_and_cache(&self, key: String, raw_bytes: Vec<u8>) -> Result<DecodedImage> {
        if let Some(hit) = self.get_decoded(&key) {
            return Ok(hit);
        }
        let decoded = tokio::task::spawn_blocking(move || -> Result<DecodedImage> {
            let dyn_img = image::load_from_memory(&raw_bytes)?;
            let rgba = dyn_img.to_rgba8();
            let (width, height) = rgba.dimensions();
            Ok(DecodedImage {
                width,
                height,
                rgba: Arc::new(rgba.into_raw()),
            })
        })
        .await??;

        self.put_decoded(key, decoded.clone());
        Ok(decoded)
    }

    pub fn clear_memory(&self) {
        let mut guard = self.mem.lock().unwrap();
        guard.entries.clear();
        guard.current_bytes = 0;
    }

    pub fn disk_dir(&self) -> &Path {
        &self.disk_dir
    }

    fn disk_path(&self, key: &str) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        self.disk_dir.join(format!("{:016x}.img", hasher.finish()))
    }
}
