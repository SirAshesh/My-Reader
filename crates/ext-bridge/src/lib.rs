pub mod android_jni;
pub mod suwayomi;

use anyhow::Result;
use async_trait::async_trait;
use myreader_core::{Chapter, ExtensionInfo, Manga, MangaPage, Page, SourceInfo};

pub use suwayomi::SuwayomiBridge;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogKind {
    Popular,
    Latest,
    Search,
}

/// Platform-agnostic extension runtime contract.
/// - Windows: backed by `SuwayomiBridge` (local sidecar or remote Suwayomi-Server).
/// - Android: backed by `AndroidJniBridge` (`DexClassLoader` + Mihon `extensions-lib`) or `SuwayomiBridge`.
#[async_trait]
pub trait ExtensionHost: Send + Sync {
    async fn list_extensions(&self) -> Result<Vec<ExtensionInfo>>;
    async fn install_apk_bytes(&self, filename: &str, apk_bytes: Vec<u8>) -> Result<()>;
    async fn uninstall_extension(&self, pkg_name: &str) -> Result<()>;
    async fn list_sources(&self) -> Result<Vec<SourceInfo>>;
    async fn fetch_catalog(
        &self,
        source_id: &str,
        kind: CatalogKind,
        query_text: Option<&str>,
        page: u32,
    ) -> Result<MangaPage>;
    async fn fetch_manga_and_chapters(&self, manga: &Manga) -> Result<(Manga, Vec<Chapter>)>;
    async fn fetch_pages(&self, chapter: &Chapter) -> Result<Vec<Page>>;
    async fn fetch_image_bytes(&self, image_url: &str) -> Result<Vec<u8>>;
}
