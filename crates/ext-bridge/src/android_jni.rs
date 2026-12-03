#![cfg(target_os = "android")]

use anyhow::{Context, Result, anyhow};
use async_trait::async_trait;
use jni::JavaVM;
use jni::objects::{GlobalRef, JObject, JString, JValue};
use myreader_core::{Chapter, ExtensionInfo, Manga, MangaPage, Page, SourceInfo};
use std::sync::OnceLock;

use crate::{CatalogKind, ExtensionHost};

static ANDROID_JVM: OnceLock<(JavaVM, GlobalRef)> = OnceLock::new();

/// Called once from Android JNI `nativeInitBridge` so Rust can invoke Kotlin's `DexClassLoader` host.
pub fn register_android_bridge(jvm: JavaVM, bridge_obj: GlobalRef) {
    let _ = ANDROID_JVM.set((jvm, bridge_obj));
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_myreader_bridge_ExtensionHostBridge_nativeInitBridge(
    env: jni::JNIEnv,
    _class: jni::objects::JClass,
    bridge_obj: JObject,
) {
    if let (Ok(jvm), Ok(global)) = (env.get_java_vm(), env.new_global_ref(bridge_obj)) {
        register_android_bridge(jvm, global);
    }
}

/// Native Android ART + `DexClassLoader` bridge communicating via JNI with Kotlin `ExtensionHostBridge`.
#[derive(Clone, Default)]
pub struct AndroidJniBridge;

impl AndroidJniBridge {
    fn call_json(&self, method: &str, arg_json: &str) -> Result<String> {
        let (jvm, obj) = ANDROID_JVM
            .get()
            .ok_or_else(|| anyhow!("Android JNI ExtensionHostBridge not initialized"))?;
        let mut env = jvm.attach_current_thread()?;
        let jarg = env.new_string(arg_json)?;
        let ret = env.call_method(
            obj.as_obj(),
            method,
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&JObject::from(jarg))],
        )?;
        let jstr = JString::from(ret.l()?);
        let rust_str: String = env.get_string(&jstr)?.into();
        Ok(rust_str)
    }
}

#[async_trait]
impl ExtensionHost for AndroidJniBridge {
    async fn list_extensions(&self) -> Result<Vec<ExtensionInfo>> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let json = this.call_json("listExtensionsJson", "{}")?;
            Ok(serde_json::from_str(&json)?)
        })
        .await?
    }

    async fn install_apk_bytes(&self, filename: &str, apk_bytes: Vec<u8>) -> Result<()> {
        let this = self.clone();
        let name = filename.to_string();
        tokio::task::spawn_blocking(move || {
            let payload = serde_json::json!({
                "filename": name,
                "size": apk_bytes.len(),
            });
            let _ = apk_bytes;
            let _ = this.call_json("installApkPathJson", &payload.to_string())?;
            Ok(())
        })
        .await?
    }

    async fn uninstall_extension(&self, pkg_name: &str) -> Result<()> {
        let this = self.clone();
        let pkg = pkg_name.to_string();
        tokio::task::spawn_blocking(move || {
            let _ = this.call_json("uninstallExtensionJson", &serde_json::json!({ "pkg": pkg }).to_string())?;
            Ok(())
        })
        .await?
    }

    async fn list_sources(&self) -> Result<Vec<SourceInfo>> {
        let this = self.clone();
        tokio::task::spawn_blocking(move || {
            let json = this.call_json("listSourcesJson", "{}")?;
            Ok(serde_json::from_str(&json)?)
        })
        .await?
    }

    async fn fetch_catalog(
        &self,
        source_id: &str,
        kind: CatalogKind,
        query_text: Option<&str>,
        page: u32,
    ) -> Result<MangaPage> {
        let this = self.clone();
        let payload = serde_json::json!({
            "sourceId": source_id,
            "kind": match kind {
                CatalogKind::Popular => "popular",
                CatalogKind::Latest => "latest",
                CatalogKind::Search => "search",
            },
            "query": query_text,
            "page": page,
        });
        tokio::task::spawn_blocking(move || {
            let json = this.call_json("fetchCatalogJson", &payload.to_string())?;
            Ok(serde_json::from_str(&json)?)
        })
        .await?
    }

    async fn fetch_manga_and_chapters(&self, manga: &Manga) -> Result<(Manga, Vec<Chapter>)> {
        let this = self.clone();
        let payload = serde_json::to_string(manga)?;
        tokio::task::spawn_blocking(move || {
            let json = this.call_json("fetchMangaAndChaptersJson", &payload)?;
            let val: serde_json::Value = serde_json::from_str(&json)?;
            let m: Manga = serde_json::from_value(val["manga"].clone())
                .context("Missing manga in Android bridge response")?;
            let ch: Vec<Chapter> = serde_json::from_value(val["chapters"].clone())
                .context("Missing chapters in Android bridge response")?;
            Ok((m, ch))
        })
        .await?
    }

    async fn fetch_pages(&self, chapter: &Chapter) -> Result<Vec<Page>> {
        let this = self.clone();
        let payload = serde_json::to_string(chapter)?;
        tokio::task::spawn_blocking(move || {
            let json = this.call_json("fetchPagesJson", &payload)?;
            Ok(serde_json::from_str(&json)?)
        })
        .await?
    }

    async fn fetch_image_bytes(&self, image_url: &str) -> Result<Vec<u8>> {
        let client = reqwest::Client::new();
        let bytes = client.get(image_url).send().await?.error_for_status()?.bytes().await?;
        Ok(bytes.to_vec())
    }
}
