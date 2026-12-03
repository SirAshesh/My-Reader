pub mod state;

use anyhow::Result;
use myreader_core::{Chapter, Manga, ReadingMode, SourceBackend, backup, local, repo};
use myreader_ext_bridge::{CatalogKind, SuwayomiBridge};
use myreader_storage::DecodedImage;
use slint::{ComponentHandle, Model, ModelRc, SharedPixelBuffer, SharedString, VecModel};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use state::AppState;

slint::include_modules!();

const DEFAULT_REPO_URL: &str =
    "https://raw.githubusercontent.com/keiyoushi/extensions/repo/index.pb";

pub fn default_data_dir() -> PathBuf {
    #[cfg(not(target_os = "android"))]
    {
        if let Some(dirs) = directories::ProjectDirs::from("com", "myreader", "MyReader") {
            return dirs.data_local_dir().to_path_buf();
        }
    }
    PathBuf::from("myreader_data")
}

pub fn run_app(data_dir: PathBuf) -> Result<()> {
    let state = AppState::initialize(data_dir)?;
    let ui = MainWindow::new()?;

    // Restore persisted settings (theme, sidebar, bridge, repos)
    if let Ok(Some(theme_str)) = state.db.get_setting("theme_mode")
        && let Ok(theme_val) = theme_str.parse::<i32>()
    {
        ui.global::<Tokens>().set_theme_mode(theme_val);
    }
    if let Ok(Some(sb_str)) = state.db.get_setting("sidebar_mode")
        && let Ok(sb_val) = sb_str.parse::<i32>()
    {
        ui.set_sidebar_mode(sb_val);
    }
    if let Ok(Some(url)) = state.db.get_setting("suwayomi_url") {
        ui.set_suwayomi_url_input(url.into());
    }
    if let Ok(Some(jar)) = state.db.get_setting("suwayomi_jar") {
        ui.set_suwayomi_jar_input(jar.into());
    }
    if let Ok(Some(folder)) = state.db.get_setting("local_folder") {
        ui.set_local_folder_path(folder.into());
    }
    if let Ok(repos) = state.db.list_repos() {
        for (url, _) in &repos {
            if url.contains("keiyoushi/extensions/repo/index.min.json") {
                let _ = state.db.remove_repo(url);
                let _ = state.db.add_repo(DEFAULT_REPO_URL, "Keiyoushi (Mihon)");
            }
        }
    }
    if state.db.list_repos().map(|r| r.is_empty()).unwrap_or(true) {
        let _ = state.db.add_repo(DEFAULT_REPO_URL, "Keiyoushi (Mihon)");
    }
    refresh_repos_ui(&ui, &state);

    refresh_library_ui(&ui, &state, "");
    refresh_local_ui(&ui, &state);
    refresh_updates_ui(&ui, &state);
    refresh_history_ui(&ui, &state);
    probe_bridge_async(ui.as_weak(), state.clone());
    wire_callbacks(&ui, state);

    ui.run()?;
    Ok(())
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub fn android_main(app: slint::android::AndroidApp) {
    let data_dir = app
        .internal_data_path()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("/data/local/tmp/myreader"));
    slint::android::init(app).expect("Failed to initialize Slint Android backend");
    if let Err(err) = run_app(data_dir) {
        eprintln!("My-Reader Android error: {err:?}");
    }
}

fn wire_callbacks(ui: &MainWindow, state: AppState) {
    // Auto-load extensions/sources/updates/history when switching tabs
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_tab_selected(move |tab| {
            let Some(ui) = weak.upgrade() else {
                return;
            };
            match tab {
                0 => refresh_library_ui(&ui, &st, ui.get_library_filter().as_str()),
                1 => {
                    if ui.get_browse_subtab() == 1 {
                        if st.repo_items.lock().unwrap().is_empty() {
                            fetch_all_repos_async(weak.clone(), st.clone());
                        }
                    } else if ui.get_bridge_connected() && ui.get_bridge_sources().row_count() == 0 {
                        ui.invoke_refresh_bridge_sources();
                    }
                }
                2 => refresh_updates_ui(&ui, &st),
                3 => refresh_history_ui(&ui, &st),
                4 => refresh_local_ui(&ui, &st),
                5 => refresh_repos_ui(&ui, &st),
                _ => {}
            }
        });
    }

    // Persist theme & sidebar mode
    {
        let st = state.clone();
        ui.on_set_theme_mode(move |mode| {
            let _ = st.db.set_setting("theme_mode", &mode.to_string());
        });
    }
    {
        let st = state.clone();
        ui.on_set_sidebar_mode(move |mode| {
            let _ = st.db.set_setting("sidebar_mode", &mode.to_string());
        });
    }

    // Filter library & category chips
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_filter_library(move |q| {
            if let Some(ui) = weak.upgrade() {
                refresh_library_ui(&ui, &st, q.as_str());
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_set_library_category(move |_| {
            if let Some(ui) = weak.upgrade() {
                refresh_library_ui(&ui, &st, ui.get_library_filter().as_str());
            }
        });
    }

    // Updates & History callbacks
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_refresh_updates(move || {
            if let Some(ui) = weak.upgrade() {
                refresh_updates_ui(&ui, &st);
                ui.set_status_text("Pembaruan disegarkan".into());
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_mark_all_updates_read(move || {
            let updates = st.db.list_recent_updates(100).unwrap_or_default();
            for u in updates {
                let _ = st.db.update_chapter_progress(&u.chapter_id, 0, true);
            }
            if let Some(ui) = weak.upgrade() {
                refresh_updates_ui(&ui, &st);
                refresh_library_ui(&ui, &st, ui.get_library_filter().as_str());
                ui.set_status_text("Semua ditandai sudah dibaca".into());
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_resume_history_chapter(move |manga_id, chapter_id| {
            if let Ok(Some(manga)) = st.db.get_manga(manga_id.as_str()) {
                *st.active_manga.lock().unwrap() = Some(manga.clone());
                if let Some(ui) = weak.upgrade() {
                    apply_manga_detail_ui(&ui, &st, &manga);
                    ui.invoke_open_chapter(chapter_id);
                }
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_delete_history_entry(move |manga_id| {
            let _ = st.db.delete_history_item(manga_id.as_str());
            if let Some(ui) = weak.upgrade() {
                refresh_history_ui(&ui, &st);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_clear_all_history(move || {
            let _ = st.db.clear_history();
            if let Some(ui) = weak.upgrade() {
                refresh_history_ui(&ui, &st);
                ui.set_status_text("Riwayat baca dibersihkan".into());
            }
        });
    }
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_filter_detail_chapters(move |q| {
            if let Some(ui) = weak.upgrade()
                && let Some(manga) = st.active_manga.lock().unwrap().clone()
            {
                let filter = q.trim().to_ascii_lowercase();
                let chapters = st.db.list_chapters(&manga.id).unwrap_or_default();
                let rows: Vec<ChapterItem> = chapters
                    .into_iter()
                    .filter(|c| filter.is_empty() || c.name.to_ascii_lowercase().contains(&filter))
                    .map(chapter_to_item)
                    .collect();
                ui.set_detail_chapters(ModelRc::new(VecModel::from(rows)));
            }
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_toggle_window_fullscreen(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_is_fullscreen(!ui.get_is_fullscreen());
            }
        });
    }

    // Pick local folder (Desktop file dialog)
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_pick_local_folder(move || {
            #[cfg(not(target_os = "android"))]
            {
                let weak = weak.clone();
                let st = st.clone();
                std::thread::spawn(move || {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        let path_str = folder.to_string_lossy().into_owned();
                        let _ = st.db.set_setting("local_folder", &path_str);
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.set_local_folder_path(path_str.clone().into());
                                ui.invoke_scan_local_folder(path_str.into());
                            }
                        });
                    }
                });
            }
            #[cfg(target_os = "android")]
            {
                let _ = (&weak, &st);
            }
        });
    }

    // Scan local folder for CBZ / ZIP / comic directories
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_scan_local_folder(move |folder| {
            let folder_str = folder.trim().to_string();
            if folder_str.is_empty() {
                return;
            }
            let _ = st.db.set_setting("local_folder", &folder_str);
            set_status(&weak, "Scanning local comics...");
            let weak_cb = weak.clone();
            let st_bg = st.clone();
            st.rt.spawn(async move {
                let p = PathBuf::from(&folder_str);
                let res = tokio::task::spawn_blocking(move || local::scan_local_library(&p)).await;
                match res {
                    Ok(Ok(items)) => {
                        let count = items.len();
                        for (manga, chapters) in items {
                            let _ = st_bg.db.upsert_manga(&manga);
                            let _ = st_bg.db.upsert_chapters(&chapters);
                        }
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                refresh_local_ui(&ui, &st_bg);
                                refresh_library_ui(&ui, &st_bg, ui.get_library_filter().as_str());
                                ui.set_status_text(
                                    format!("Scanned {count} local comic(s)").into(),
                                );
                            }
                        });
                    }
                    Ok(Err(e)) => set_status(&weak_cb, &format!("Scan error: {e}")),
                    Err(e) => set_status(&weak_cb, &format!("Task error: {e}")),
                }
            });
        });
    }

    // Add / Remove / Refresh Mihon extension repositories (Multi-Repo)
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_add_repo(move |url| {
            let repo_url = url.trim().to_string();
            if repo_url.is_empty() {
                set_status(&weak, "Masukkan URL repository terlebih dahulu");
                return;
            }
            if !repo_url.starts_with("http://") && !repo_url.starts_with("https://") {
                set_status(&weak, "URL repo harus diawali http:// atau https://");
                return;
            }
            let repo_name = derive_repo_name(&repo_url);
            if let Err(e) = st.db.add_repo(&repo_url, &repo_name) {
                set_status(&weak, &format!("Gagal menyimpan repo: {e}"));
                return;
            }
            if let Some(ui) = weak.upgrade() {
                ui.set_repo_url_input("".into());
                refresh_repos_ui(&ui, &st);
            }
            fetch_all_repos_async(weak.clone(), st.clone());
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_remove_repo(move |url| {
            let repo_url = url.trim().to_string();
            let _ = st.db.remove_repo(&repo_url);
            if let Some(ui) = weak.upgrade() {
                refresh_repos_ui(&ui, &st);
            }
            fetch_all_repos_async(weak.clone(), st.clone());
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_refresh_all_repos(move || {
            fetch_all_repos_async(weak.clone(), st.clone());
        });
    }

    // Filter repo extensions
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_filter_extensions(move |q| {
            if let Some(ui) = weak.upgrade() {
                refresh_extensions_ui(&ui, &st, q.as_str());
            }
        });
    }

    // Install .apk from Mihon repo into Bridge
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_install_repo_extension(move |apk, pkg| {
            let apk_name = apk.to_string();
            let pkg_name = pkg.to_string();
            let repo_url = st
                .repo_item_sources
                .lock()
                .unwrap()
                .get(&pkg_name)
                .cloned()
                .unwrap_or_else(|| DEFAULT_REPO_URL.to_string());
            let weak_cb = weak.clone();
            let st_bg = st.clone();
            // On Desktop Suwayomi Bridge, prefer pre-built JVM `.jar` from `index.pb` when available
            // to avoid `dex2jar` bytecode conversion issues on some APKs.
            let download_target = if st_bg.default_remote_backend() == SourceBackend::Suwayomi {
                let items = st_bg.repo_items.lock().unwrap();
                items
                    .iter()
                    .find(|e| e.pkg == pkg_name && !e.jar_url.is_empty())
                    .map(|e| e.jar_url.clone())
                    .unwrap_or_else(|| apk_name.clone())
            } else {
                apk_name.clone()
            };
            let display_name = download_target
                .rsplit('/')
                .next()
                .unwrap_or(&apk_name)
                .to_string();
            set_status(&weak, &format!("Mengunduh {display_name}..."));

            st.rt.spawn(async move {
                let apk_dir = st_bg.data_dir.join("extensions");
                match repo::download_extension_apk(&st_bg.http, &repo_url, &download_target, &apk_dir)
                    .await
                {
                    Ok(local_pkg) => {
                        let base_name = local_pkg
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("extension.jar")
                            .to_string();
                        let bytes = match tokio::fs::read(&local_pkg).await {
                            Ok(b) => b,
                            Err(e) => {
                                set_status(&weak_cb, &format!("Read extension error: {e}"));
                                return;
                            }
                        };
                        let host = st_bg.host_for(st_bg.default_remote_backend());
                        match host.install_apk_bytes(&base_name, bytes).await {
                            Ok(()) => {
                                st_bg.installed_pkgs.lock().unwrap().push(pkg_name);
                                let _ = slint::invoke_from_event_loop(move || {
                                    if let Some(ui) = weak_cb.upgrade() {
                                        refresh_extensions_ui(
                                            &ui,
                                            &st_bg,
                                            ui.get_ext_filter_input().as_str(),
                                        );
                                        ui.invoke_refresh_bridge_sources();
                                        ui.set_status_text(
                                            format!("Terpasang: {base_name} (siap di Browse Sources)").into(),
                                        );
                                    }
                                });
                            }
                            Err(e) => {
                                let msg = if e.to_string().contains("Failed to reach Suwayomi")
                                    || e.to_string().contains("connection")
                                {
                                    format!(
                                        "APK tersimpan ({}). Klik 'Aktifkan Bridge (1-Klik)' agar bisa dipasang & dibaca.",
                                        apk_name
                                    )
                                } else {
                                    format!(
                                        "APK tersimpan, namun Bridge belum siap ({e})"
                                    )
                                };
                                set_status(&weak_cb, &msg);
                            }
                        }
                    }
                    Err(e) => set_status(&weak_cb, &format!("APK download failed: {e}")),
                }
            });
        });
    }

    // Refresh bridge sources
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_refresh_bridge_sources(move || {
            set_status(&weak, "Memuat sumber komik...");
            let weak_cb = weak.clone();
            let st_bg = st.clone();
            st.rt.spawn(async move {
                let host = st_bg.host_for(st_bg.default_remote_backend());
                match host.list_sources().await {
                    Ok(sources) => {
                        {
                            let mut map = st_bg.source_names.lock().unwrap();
                            for s in &sources {
                                map.insert(s.id.clone(), s.name.clone());
                            }
                        }
                        let count = sources.len();
                        let icon_urls: Vec<Option<String>> =
                            sources.iter().map(|s| s.icon_url.clone()).collect();
                        let weak_icons = weak_cb.clone();
                        let st_icons = st_bg.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                let rows: Vec<SourceRow> = sources
                                    .into_iter()
                                    .map(|s| {
                                        let cached = s
                                            .icon_url
                                            .as_deref()
                                            .and_then(|u| st_bg.cache.get_decoded(&format!("thumb:{u}")));
                                        SourceRow {
                                            id: s.id.into(),
                                            name: s.name.into(),
                                            lang: s.lang.into(),
                                            has_icon: cached.is_some(),
                                            icon: cached
                                                .map(|d| decoded_to_slint(&d))
                                                .unwrap_or_default(),
                                        }
                                    })
                                    .collect();
                                ui.set_bridge_sources(ModelRc::new(VecModel::from(rows)));
                                ui.set_bridge_connected(true);
                                ui.set_status_text(format!("{count} sumber aktif").into());
                            }
                        });
                        for (idx, maybe_url) in icon_urls.into_iter().enumerate() {
                            if let Some(url) = maybe_url {
                                let st_one = st_icons.clone();
                                let weak_one = weak_icons.clone();
                                st_icons.rt.spawn(async move {
                                    if let Ok(decoded) = st_one.load_thumbnail(&url).await {
                                        let _ = slint::invoke_from_event_loop(move || {
                                            if let Some(ui) = weak_one.upgrade() {
                                                let model = ui.get_bridge_sources();
                                                if let Some(vm) =
                                                    model.as_any().downcast_ref::<VecModel<SourceRow>>()
                                                    && let Some(mut row) = vm.row_data(idx)
                                                {
                                                    row.has_icon = true;
                                                    row.icon = decoded_to_slint(&decoded);
                                                    vm.set_row_data(idx, row);
                                                }
                                            }
                                        });
                                    }
                                });
                            }
                        }
                    }
                    Err(e) => set_status(&weak_cb, &format!("Bridge tidak tersedia: {e}")),
                }
            });
        });
    }

    // Open source catalog (Popular)
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_open_source_catalog(move |source_id, source_name| {
            st.source_names
                .lock()
                .unwrap()
                .insert(source_id.to_string(), source_name.to_string());
            if let Some(ui) = weak.upgrade() {
                ui.set_active_source_id(source_id.clone());
                ui.set_active_source_name(source_name);
            }
            load_catalog_async(
                weak.clone(),
                st.clone(),
                source_id.to_string(),
                CatalogKind::Popular,
                None,
            );
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_load_popular_catalog(move || {
            if let Some(ui) = weak.upgrade() {
                let sid = ui.get_active_source_id().to_string();
                if !sid.is_empty() && sid != "__all__" {
                    load_catalog_async(weak.clone(), st.clone(), sid, CatalogKind::Popular, None);
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_search_source_catalog(move |query| {
            if let Some(ui) = weak.upgrade() {
                let sid = ui.get_active_source_id().to_string();
                if sid.is_empty() || sid == "__all__" {
                    search_all_sources_async(weak.clone(), st.clone(), query.to_string());
                } else {
                    load_catalog_async(
                        weak.clone(),
                        st.clone(),
                        sid,
                        CatalogKind::Search,
                        Some(query.to_string()),
                    );
                }
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_search_all_sources(move |query| {
            search_all_sources_async(weak.clone(), st.clone(), query.to_string());
        });
    }

    // Pick & Import .tachibk backup
    {
        let weak = ui.as_weak();
        ui.on_pick_tachibk_file(move || {
            #[cfg(not(target_os = "android"))]
            {
                let weak = weak.clone();
                std::thread::spawn(move || {
                    if let Some(file) = rfd::FileDialog::new()
                        .add_filter("Mihon Backup", &["tachibk", "proto.gz"])
                        .pick_file()
                    {
                        let p = file.to_string_lossy().into_owned();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.set_backup_path_input(p.into());
                            }
                        });
                    }
                });
            }
            #[cfg(target_os = "android")]
            {
                let _ = &weak;
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_import_tachibk_file(move |path| {
            let path_str = path.trim().to_string();
            if path_str.is_empty() {
                return;
            }
            set_status(&weak, "Importing Mihon .tachibk...");
            let weak_cb = weak.clone();
            let st_bg = st.clone();
            st.rt.spawn(async move {
                let backend = st_bg.default_remote_backend();
                let res = tokio::task::spawn_blocking(move || {
                    backup::decode_tachibk_file(Path::new(&path_str), backend)
                })
                .await;
                match res {
                    Ok(Ok(imported)) => {
                        let m_count = imported.manga.len();
                        let c_count = imported.chapters.len();
                        for m in &imported.manga {
                            let _ = st_bg.db.upsert_manga(m);
                        }
                        let _ = st_bg.db.upsert_chapters(&imported.chapters);
                        let summary = format!(
                            "Imported {m_count} manga, {c_count} chapters ({} categories, {} sources).",
                            imported.category_count, imported.source_count
                        );
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                ui.set_backup_summary(summary.into());
                                refresh_library_ui(&ui, &st_bg, ui.get_library_filter().as_str());
                                ui.set_status_text("Backup imported!".into());
                            }
                        });
                    }
                    Ok(Err(e)) => set_status(&weak_cb, &format!("Backup import error: {e}")),
                    Err(e) => set_status(&weak_cb, &format!("Task error: {e}")),
                }
            });
        });
    }

    // Suwayomi settings & sidecar
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_test_suwayomi_connection(move |url| {
            let url_str = url.trim().to_string();
            st.suwayomi.set_base_url(&url_str);
            let _ = st.db.set_setting("suwayomi_url", &url_str);
            probe_bridge_async(weak.clone(), st.clone());
        });
    }

    {
        let weak = ui.as_weak();
        ui.on_pick_suwayomi_jar(move || {
            #[cfg(not(target_os = "android"))]
            {
                let weak = weak.clone();
                std::thread::spawn(move || {
                    if let Some(file) = rfd::FileDialog::new()
                        .add_filter("Suwayomi JAR", &["jar"])
                        .pick_file()
                    {
                        let p = file.to_string_lossy().into_owned();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak.upgrade() {
                                ui.set_suwayomi_jar_input(p.into());
                            }
                        });
                    }
                });
            }
            #[cfg(target_os = "android")]
            {
                let _ = &weak;
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_setup_bridge_auto(move || {
            let weak_cb = weak.clone();
            let st_bg = st.clone();
            if let Some(ui) = weak.upgrade() {
                ui.set_bridge_busy(true);
                ui.set_bridge_status("Bridge: Menyiapkan...".into());
                ui.set_status_text("Memeriksa Java & Bridge...".into());
            }

            st.rt.spawn(async move {
                // 1. Check if already running
                if let Ok(info) = st_bg.suwayomi.ping().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_cb.upgrade() {
                            ui.set_bridge_busy(false);
                            ui.set_bridge_connected(true);
                            ui.set_bridge_status(format!("Bridge Aktif: {info}").into());
                            ui.set_status_text("Bridge sudah aktif!".into());
                            ui.invoke_refresh_bridge_sources();
                        }
                    });
                    return;
                }

                // 2. Ensure Java is installed
                if !SuwayomiBridge::has_java().await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_cb.upgrade() {
                            ui.set_bridge_busy(false);
                            ui.set_bridge_status("Bridge: Java belum terpasang".into());
                            ui.set_status_text(
                                "Java (JRE/JDK 17+) belum ditemukan. Silakan install Java terlebih dahulu.".into(),
                            );
                        }
                    });
                    return;
                }

                // 3. Find or download Suwayomi-Server.jar
                let bridge_dir = st_bg.data_dir.join("bridge");
                let saved_jar = st_bg
                    .db
                    .get_setting("suwayomi_jar")
                    .ok()
                    .flatten()
                    .map(PathBuf::from)
                    .filter(|p| p.exists());

                let jar_res = if let Some(p) = saved_jar {
                    Ok(p)
                } else {
                    let weak_prog = weak_cb.clone();
                    SuwayomiBridge::download_latest_jar(&st_bg.http, &bridge_dir, move |msg| {
                        set_status(&weak_prog, &msg);
                    })
                    .await
                };

                let jar = match jar_res {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                ui.set_bridge_busy(false);
                                ui.set_bridge_status("Bridge: Gagal mengunduh".into());
                                ui.set_status_text(format!("Gagal unduh Bridge: {e}").into());
                            }
                        });
                        return;
                    }
                };

                let jar_str = jar.to_string_lossy().into_owned();
                let _ = st_bg.db.set_setting("suwayomi_jar", &jar_str);
                let _ = slint::invoke_from_event_loop({
                    let weak_u = weak_cb.clone();
                    let j = jar_str.clone();
                    move || {
                        if let Some(ui) = weak_u.upgrade() {
                            ui.set_suwayomi_jar_input(j.into());
                            ui.set_status_text("Menyalakan Suwayomi Bridge...".into());
                        }
                    }
                });

                // 4. Start sidecar & wait until ready
                if let Err(e) = st_bg.suwayomi.start_local_sidecar(
                    &jar,
                    4567,
                    &st_bg.data_dir.join("suwayomi_data"),
                ) {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_cb.upgrade() {
                            ui.set_bridge_busy(false);
                            ui.set_status_text(format!("Gagal menyalakan Bridge: {e}").into());
                        }
                    });
                    return;
                }

                match st_bg.suwayomi.wait_until_ready(60).await {
                    Ok(info) => {
                        // Also auto-install any previously downloaded JAR/APK in extensions/
                        let ext_dir = st_bg.data_dir.join("extensions");
                        if let Ok(entries) = std::fs::read_dir(&ext_dir) {
                            for entry in entries.flatten() {
                                let p = entry.path();
                                let ext = p.extension().and_then(|e| e.to_str());
                                let should_install = match ext {
                                    Some("jar") => true,
                                    Some("apk") => !p.with_extension("jar").exists(),
                                    _ => false,
                                };
                                if should_install
                                    && let Ok(bytes) = tokio::fs::read(&p).await
                                    && let Some(name) = p.file_name().and_then(|n| n.to_str())
                                {
                                    let _ = st_bg
                                        .host_for(st_bg.default_remote_backend())
                                        .install_apk_bytes(name, bytes)
                                        .await;
                                }
                            }
                        }

                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                ui.set_bridge_busy(false);
                                ui.set_bridge_connected(true);
                                ui.set_bridge_status(format!("Bridge Aktif: {info}").into());
                                ui.set_status_text("Bridge siap digunakan!".into());
                                ui.invoke_refresh_bridge_sources();
                            }
                        });
                    }
                    Err(e) => {
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                ui.set_bridge_busy(false);
                                ui.set_bridge_status("Bridge: Timeout booting".into());
                                ui.set_status_text(format!("{e}").into());
                            }
                        });
                    }
                }
            });
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_start_suwayomi_sidecar(move |jar_path| {
            let jar_str = jar_path.trim().to_string();
            let chosen = if jar_str.is_empty() {
                SuwayomiBridge::find_sidecar_jar(&st.data_dir.join("bridge"))
            } else {
                Some(PathBuf::from(&jar_str))
            };
            let Some(jar) = chosen else {
                set_status(
                    &weak,
                    "Please pick Suwayomi-Server.jar or place it in data/bridge/",
                );
                return;
            };
            let _ = st
                .db
                .set_setting("suwayomi_jar", &jar.to_string_lossy());
            match st
                .suwayomi
                .start_local_sidecar(&jar, 4567, &st.data_dir.join("suwayomi_data"))
            {
                Ok(()) => {
                    set_status(&weak, "Starting Suwayomi sidecar on :4567...");
                    let weak_cb = weak.clone();
                    let st_bg = st.clone();
                    st.rt.spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                        probe_bridge_async(weak_cb, st_bg);
                    });
                }
                Err(e) => set_status(&weak, &format!("Sidecar failed: {e}")),
            }
        });
    }

    // Open Manga Detail
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_open_manga(move |manga_id| {
            let mid = manga_id.to_string();
            let cached = st.catalog_cache.lock().unwrap().get(&mid).cloned();
            let stored = st.db.get_manga(&mid).ok().flatten();
            let Some(manga) = stored.or(cached) else {
                set_status(&weak, "Manga not found");
                return;
            };

            *st.active_manga.lock().unwrap() = Some(manga.clone());
            if let Some(ui) = weak.upgrade() {
                apply_manga_detail_ui(&ui, &st, &manga);
            }

            if manga.backend != SourceBackend::Local {
                let weak_cb = weak.clone();
                let st_bg = st.clone();
                st.rt.spawn(async move {
                    let host = st_bg.host_for(manga.backend);
                    if let Ok((updated, chapters)) = host.fetch_manga_and_chapters(&manga).await {
                        let _ = st_bg.db.upsert_manga(&updated);
                        let _ = st_bg.db.upsert_chapters(&chapters);
                        *st_bg.active_manga.lock().unwrap() = Some(updated.clone());
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(ui) = weak_cb.upgrade() {
                                apply_manga_detail_ui(&ui, &st_bg, &updated);
                            }
                        });
                    }
                });
            }
        });
    }

    // Toggle Library favorite
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_toggle_library_favorite(move || {
            let mut guard = st.active_manga.lock().unwrap();
            if let Some(m) = guard.as_mut() {
                m.in_library = !m.in_library;
                let _ = st.db.upsert_manga(m);
                let _ = st.db.set_manga_in_library(&m.id, m.in_library);
                let new_val = m.in_library;
                drop(guard);
                if let Some(ui) = weak.upgrade() {
                    ui.set_detail_in_library(new_val);
                    refresh_library_ui(&ui, &st, ui.get_library_filter().as_str());
                }
            }
        });
    }

    // Set reading mode from Detail
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_set_reading_mode(move |mode_int| {
            let mode = ReadingMode::from_i32(mode_int);
            let mut guard = st.active_manga.lock().unwrap();
            if let Some(m) = guard.as_mut() {
                m.reading_mode = mode;
                let _ = st.db.set_manga_reading_mode(&m.id, mode);
            }
            if let Some(ui) = weak.upgrade() {
                ui.set_detail_reading_mode(mode.as_i32());
            }
        });
    }

    // Continue reading (first unread or latest chapter)
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_continue_reading(move || {
            let manga = st.active_manga.lock().unwrap().clone();
            if let Some(m) = manga
                && let Ok(chapters) = st.db.list_chapters(&m.id)
                && let Some(target) = chapters
                    .iter()
                    .rev()
                    .find(|c| !c.read)
                    .or_else(|| chapters.last())
                && let Some(ui) = weak.upgrade()
            {
                ui.invoke_open_chapter(target.id.clone().into());
            }
        });
    }

    // Open Chapter in High-Speed Reader
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_open_chapter(move |chapter_id| {
            let cid = chapter_id.to_string();
            let Some(manga) = st.active_manga.lock().unwrap().clone() else {
                return;
            };
            let chapters = st.db.list_chapters(&manga.id).unwrap_or_default();
            let ch_idx = chapters.iter().position(|c| c.id == cid);
            let Some(pos) = ch_idx else {
                return;
            };
            let chapter = chapters[pos].clone();
            // Chapters are ordered DESC by chapter_number, so "next" chapter is pos > 0
            let has_next_ch = pos > 0;

            let _ = st.db.upsert_manga(&manga);
            let _ = st.db.record_history(&manga.id, &chapter.id, &chapter.name);

            *st.active_chapter.lock().unwrap() = Some(chapter.clone());
            let resume_page = chapter.last_page_read as usize;
            *st.active_page_index.lock().unwrap() = resume_page;

            if let Some(ui) = weak.upgrade() {
                ui.set_reader_title(manga.title.clone().into());
                ui.set_reader_chapter_name(chapter.name.clone().into());
                ui.set_reader_mode(manga.reading_mode.as_i32());
                ui.set_reader_has_next_chapter(has_next_ch);
                ui.set_reader_hud_visible(true);
                ui.set_reader_open(true);
            }
            set_status(&weak, "Loading pages...");

            let weak_cb = weak.clone();
            let st_bg = st.clone();
            st.rt.spawn(async move {
                let pages_res = if manga.backend == SourceBackend::Local {
                    let p = PathBuf::from(&chapter.url);
                    tokio::task::spawn_blocking(move || local::list_local_pages(&p))
                        .await
                        .unwrap_or_else(|e| Err(anyhow::anyhow!(e)))
                } else {
                    st_bg.host_for(manga.backend).fetch_pages(&chapter).await
                };

                match pages_res {
                    Ok(pages) if !pages.is_empty() => {
                        let total = pages.len();
                        let start_idx = resume_page.min(total - 1);
                        *st_bg.active_pages.lock().unwrap() = pages;
                        *st_bg.active_page_index.lock().unwrap() = start_idx;

                        let _ = slint::invoke_from_event_loop({
                            let weak_inner = weak_cb.clone();
                            move || {
                                if let Some(ui) = weak_inner.upgrade() {
                                    ui.set_reader_total_pages(total as i32);
                                    ui.set_reader_page_index(start_idx as i32);
                                }
                            }
                        });

                        if manga.reading_mode == ReadingMode::Webtoon {
                            load_webtoon_strip(weak_cb, st_bg, manga.backend).await;
                        } else {
                            display_reader_page(weak_cb, st_bg, manga.backend, start_idx).await;
                        }
                    }
                    Ok(_) => set_status(&weak_cb, "No pages found in chapter"),
                    Err(e) => set_status(&weak_cb, &format!("Failed to load pages: {e}")),
                }
            });
        });
    }

    // Reader navigation
    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_reader_next_page(move || {
            let total = st.active_pages.lock().unwrap().len();
            let mut idx_guard = st.active_page_index.lock().unwrap();
            if *idx_guard + 1 < total {
                *idx_guard += 1;
                let next_idx = *idx_guard;
                drop(idx_guard);
                let backend = st
                    .active_manga
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|m| m.backend)
                    .unwrap_or(SourceBackend::Local);
                let weak_cb = weak.clone();
                let st_bg = st.clone();
                st.rt.spawn(async move {
                    display_reader_page(weak_cb, st_bg, backend, next_idx).await;
                });
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_reader_prev_page(move || {
            let mut idx_guard = st.active_page_index.lock().unwrap();
            if *idx_guard > 0 {
                *idx_guard -= 1;
                let prev_idx = *idx_guard;
                drop(idx_guard);
                let backend = st
                    .active_manga
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|m| m.backend)
                    .unwrap_or(SourceBackend::Local);
                let weak_cb = weak.clone();
                let st_bg = st.clone();
                st.rt.spawn(async move {
                    display_reader_page(weak_cb, st_bg, backend, prev_idx).await;
                });
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_reader_set_mode(move |mode_int| {
            let mode = ReadingMode::from_i32(mode_int);
            let backend = {
                let mut guard = st.active_manga.lock().unwrap();
                if let Some(m) = guard.as_mut() {
                    m.reading_mode = mode;
                    let _ = st.db.set_manga_reading_mode(&m.id, mode);
                    m.backend
                } else {
                    SourceBackend::Local
                }
            };
            let idx = *st.active_page_index.lock().unwrap();
            if let Some(ui) = weak.upgrade() {
                ui.set_reader_mode(mode.as_i32());
                ui.set_detail_reading_mode(mode.as_i32());
            }
            let weak_cb = weak.clone();
            let st_bg = st.clone();
            st.rt.spawn(async move {
                if mode == ReadingMode::Webtoon {
                    load_webtoon_strip(weak_cb, st_bg, backend).await;
                } else {
                    display_reader_page(weak_cb, st_bg, backend, idx).await;
                }
            });
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_reader_next_chapter(move || {
            let Some(manga) = st.active_manga.lock().unwrap().clone() else {
                return;
            };
            let Some(cur) = st.active_chapter.lock().unwrap().clone() else {
                return;
            };
            let chapters = st.db.list_chapters(&manga.id).unwrap_or_default();
            if let Some(pos) = chapters.iter().position(|c| c.id == cur.id)
                && pos > 0
                && let Some(ui) = weak.upgrade()
            {
                ui.invoke_open_chapter(chapters[pos - 1].id.clone().into());
            }
        });
    }

    {
        let weak = ui.as_weak();
        let st = state.clone();
        ui.on_close_reader(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_reader_open(false);
                ui.set_reader_webtoon_pages(ModelRc::new(VecModel::default()));
                if let Some(m) = st.active_manga.lock().unwrap().clone() {
                    apply_manga_detail_ui(&ui, &st, &m);
                }
            }
        });
    }
}

async fn display_reader_page(
    weak: slint::Weak<MainWindow>,
    st: AppState,
    backend: SourceBackend,
    page_idx: usize,
) {
    let pages = st.active_pages.lock().unwrap().clone();
    let Some(page) = pages.get(page_idx).cloned() else {
        return;
    };
    let total = pages.len();

    if let Some(ch) = st.active_chapter.lock().unwrap().as_ref() {
        let is_read = page_idx + 1 >= total;
        let _ = st.db.update_chapter_progress(&ch.id, page_idx as u32, is_read);
    }

    st.spawn_prefetch(backend, page_idx);

    match st.load_decoded_page(backend, &page).await {
        Ok(decoded) => {
            let aspect = (decoded.height.max(1) as f32) / (decoded.width.max(1) as f32);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_reader_page_index(page_idx as i32);
                    ui.set_reader_image_aspect(aspect);
                    ui.set_reader_current_image(decoded_to_slint(&decoded));
                    ui.set_status_text(format!("Page {} / {}", page_idx + 1, total).into());
                }
            });
        }
        Err(e) => set_status(&weak, &format!("Page decode error: {e}")),
    }
}

async fn load_webtoon_strip(
    weak: slint::Weak<MainWindow>,
    st: AppState,
    backend: SourceBackend,
) {
    let pages = st.active_pages.lock().unwrap().clone();
    let total = pages.len();
    if let Some(ch) = st.active_chapter.lock().unwrap().as_ref() {
        let _ = st.db.update_chapter_progress(&ch.id, total as u32, true);
    }

    let _ = slint::invoke_from_event_loop({
        let weak_init = weak.clone();
        move || {
            if let Some(ui) = weak_init.upgrade() {
                ui.set_reader_webtoon_pages(ModelRc::new(VecModel::default()));
                ui.set_status_text(format!("Loading {total} webtoon pages...").into());
            }
        }
    });

    let handles: Vec<_> = pages
        .into_iter()
        .map(|page| {
            let st_one = st.clone();
            st.rt.spawn(async move { st_one.load_decoded_page(backend, &page).await })
        })
        .collect();

    for (idx, handle) in handles.into_iter().enumerate() {
        if let Ok(Ok(decoded)) = handle.await {
            let weak_push = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak_push.upgrade()
                    && ui.get_reader_open()
                {
                    let model = ui.get_reader_webtoon_pages();
                    if let Some(vec_model) = model.as_any().downcast_ref::<VecModel<WebtoonPageItem>>() {
                        let aspect = (decoded.height.max(1) as f32) / (decoded.width.max(1) as f32);
                        vec_model.push(WebtoonPageItem {
                            index: idx as i32,
                            aspect,
                            img: decoded_to_slint(&decoded),
                        });
                    }
                    ui.set_status_text(format!("Termuat {} / {} halaman", idx + 1, total).into());
                }
            });
        }
    }
}

fn decoded_to_slint(decoded: &DecodedImage) -> slint::Image {
    let buf = SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
        &decoded.rgba,
        decoded.width,
        decoded.height,
    );
    slint::Image::from_rgba8(buf)
}

fn load_catalog_async(
    weak: slint::Weak<MainWindow>,
    st: AppState,
    source_id: String,
    kind: CatalogKind,
    query: Option<String>,
) {
    let my_gen = st.catalog_search_gen.fetch_add(1, Ordering::SeqCst) + 1;
    set_status(&weak, "Loading catalog...");
    let rt = st.rt.clone();
    rt.spawn(async move {
        let host = st.host_for(st.default_remote_backend());
        match host
            .fetch_catalog(&source_id, kind, query.as_deref(), 1)
            .await
        {
            Ok(page) => {
                if st.catalog_search_gen.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                let mut cache = st.catalog_cache.lock().unwrap();
                for m in &page.items {
                    cache.insert(m.id.clone(), m.clone());
                }
                drop(cache);
                let items = page.items;
                let count = items.len();
                let weak_ui = weak.clone();
                let st_ui = st.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if st_ui.catalog_search_gen.load(Ordering::SeqCst) != my_gen {
                        return;
                    }
                    if let Some(ui) = weak_ui.upgrade() {
                        set_grid_rows(
                            &ui,
                            &st_ui,
                            GridTarget::Catalog,
                            &items,
                        );
                        ui.set_status_text(format!("{count} komik ditemukan").into());
                    }
                });
            }
            Err(e) => {
                if st.catalog_search_gen.load(Ordering::SeqCst) == my_gen {
                    set_status(&weak, &format!("Catalog error: {e}"));
                }
            }
        }
    });
}

fn search_all_sources_async(weak: slint::Weak<MainWindow>, st: AppState, raw_query: String) {
    let query = raw_query.trim().to_string();
    if query.is_empty() {
        set_status(&weak, "Masukkan kata kunci pencarian dulu");
        return;
    }

    let my_gen = st.catalog_search_gen.fetch_add(1, Ordering::SeqCst) + 1;
    if let Some(ui) = weak.upgrade() {
        ui.set_active_source_id("__all__".into());
        ui.set_active_source_name("Semua Sumber".into());
        ui.set_status_text(format!("Mencari \"{query}\" di semua sumber...").into());
    }

    let rt = st.rt.clone();
    rt.spawn(async move {
        let host = st.host_for(st.default_remote_backend());
        let sources = match host.list_sources().await {
            Ok(list) => list,
            Err(e) => {
                if st.catalog_search_gen.load(Ordering::SeqCst) == my_gen {
                    set_status(&weak, &format!("Bridge tidak tersedia: {e}"));
                }
                return;
            }
        };

        {
            let mut map = st.source_names.lock().unwrap();
            for s in &sources {
                map.insert(s.id.clone(), s.name.clone());
            }
        }

        let remote_sources: Vec<_> = sources.into_iter().filter(|s| s.id != "0").collect();
        let total = remote_sources.len();
        if total == 0 {
            if st.catalog_search_gen.load(Ordering::SeqCst) == my_gen {
                let weak_ui = weak.clone();
                let st_ui = st.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak_ui.upgrade() {
                        set_grid_rows(&ui, &st_ui, GridTarget::Catalog, &[]);
                        ui.set_status_text("Belum ada extension sumber terpasang".into());
                    }
                });
            }
            return;
        }

        let sem = Arc::new(tokio::sync::Semaphore::new(6));
        let mut join_set = tokio::task::JoinSet::new();
        for (idx, src) in remote_sources.into_iter().enumerate() {
            let host_one = host.clone();
            let q_one = query.clone();
            let sem_one = sem.clone();
            join_set.spawn(async move {
                let _permit = sem_one.acquire_owned().await.ok();
                let res = tokio::time::timeout(
                    std::time::Duration::from_secs(12),
                    host_one.fetch_catalog(&src.id, CatalogKind::Search, Some(&q_one), 1),
                )
                .await;
                let items = match res {
                    Ok(Ok(page)) => page.items,
                    _ => Vec::new(),
                };
                (idx, items)
            });
        }

        let mut per_source: Vec<(usize, Vec<Manga>)> = Vec::with_capacity(total);
        let mut done = 0usize;
        let mut found_so_far = 0usize;
        while let Some(joined) = join_set.join_next().await {
            if st.catalog_search_gen.load(Ordering::SeqCst) != my_gen {
                join_set.abort_all();
                return;
            }
            done += 1;
            if let Ok((idx, items)) = joined {
                found_so_far += items.len();
                per_source.push((idx, items));
            }
            set_status(
                &weak,
                &format!("Mencari ({done}/{total} sumber): {found_so_far} komik..."),
            );
        }

        if st.catalog_search_gen.load(Ordering::SeqCst) != my_gen {
            return;
        }

        per_source.sort_by_key(|(idx, _)| *idx);
        let mut matched_sources = 0usize;
        let mut combined = Vec::new();
        for (_, items) in per_source {
            if !items.is_empty() {
                matched_sources += 1;
                combined.extend(items);
            }
        }

        {
            let mut cache = st.catalog_cache.lock().unwrap();
            for m in &combined {
                cache.insert(m.id.clone(), m.clone());
            }
        }

        let count = combined.len();
        let weak_ui = weak.clone();
        let st_ui = st.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if st_ui.catalog_search_gen.load(Ordering::SeqCst) != my_gen {
                return;
            }
            if let Some(ui) = weak_ui.upgrade() {
                set_grid_rows(&ui, &st_ui, GridTarget::Catalog, &combined);
                ui.set_status_text(
                    format!("{count} komik dari {matched_sources}/{total} sumber").into(),
                );
            }
        });
    });
}

fn probe_bridge_async(weak: slint::Weak<MainWindow>, st: AppState) {
    let rt = st.rt.clone();
    rt.spawn(async move {
        if let Ok(info) = st.suwayomi.ping().await {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_bridge_connected(true);
                    ui.set_bridge_status(format!("Bridge Aktif: {info}").into());
                    ui.set_status_text(format!("Terhubung ke {info}").into());
                }
            });
            return;
        }

        // If the user already set up Suwayomi JAR previously, auto-boot it silently in background
        let saved_jar = st
            .db
            .get_setting("suwayomi_jar")
            .ok()
            .flatten()
            .map(PathBuf::from)
            .filter(|p| p.exists())
            .or_else(|| SuwayomiBridge::find_sidecar_jar(&st.data_dir.join("bridge")));

        if let Some(jar) = saved_jar
            && SuwayomiBridge::has_java().await
            && st
                .suwayomi
                .start_local_sidecar(&jar, 4567, &st.data_dir.join("suwayomi_data"))
                .is_ok()
        {
            set_status(&weak, "Menyalakan Bridge otomatis...");
            if let Ok(info) = st.suwayomi.wait_until_ready(45).await {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_bridge_connected(true);
                        ui.set_bridge_status(format!("Bridge Aktif: {info}").into());
                        ui.set_status_text(format!("Bridge siap ({info})").into());
                    }
                });
                return;
            }
        }

        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_bridge_connected(false);
                ui.set_bridge_status("Bridge: Belum aktif (Klik untuk setup 1-klik)".into());
            }
        });
    });
}

#[derive(Clone, Copy)]
enum GridTarget {
    Library,
    Local,
    Catalog,
}

fn set_grid_rows(ui: &MainWindow, st: &AppState, target: GridTarget, items: &[Manga]) {
    let cards: Vec<MangaCard> = items.iter().map(|m| manga_to_card(st, m)).collect();
    let grid_rows: Vec<MangaGridRow> = cards
        .chunks(5)
        .map(|chunk| MangaGridRow {
            cards: ModelRc::new(VecModel::from(chunk.to_vec())),
        })
        .collect();
    let model = ModelRc::new(VecModel::from(grid_rows));
    match target {
        GridTarget::Library => ui.set_library_rows(model),
        GridTarget::Local => ui.set_local_rows(model),
        GridTarget::Catalog => ui.set_catalog_rows(model),
    }

    let weak = ui.as_weak();
    for (flat_idx, manga) in items.iter().enumerate() {
        if manga.thumbnail_url.is_empty() {
            continue;
        }
        let key = format!("thumb:{}", manga.thumbnail_url);
        if st.cache.get_decoded(&key).is_some() {
            continue;
        }
        let url = manga.thumbnail_url.clone();
        let st_bg = st.clone();
        let weak_bg = weak.clone();
        let row_idx = flat_idx / 5;
        let col_idx = flat_idx % 5;
        st.rt.spawn(async move {
            if let Ok(decoded) = st_bg.load_thumbnail(&url).await {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak_bg.upgrade() {
                        let rows_model = match target {
                            GridTarget::Library => ui.get_library_rows(),
                            GridTarget::Local => ui.get_local_rows(),
                            GridTarget::Catalog => ui.get_catalog_rows(),
                        };
                        if let Some(row) = rows_model.row_data(row_idx)
                            && let Some(cards_vm) =
                                row.cards.as_any().downcast_ref::<VecModel<MangaCard>>()
                            && let Some(mut card) = cards_vm.row_data(col_idx)
                        {
                            card.has_cover = true;
                            card.cover = decoded_to_slint(&decoded);
                            cards_vm.set_row_data(col_idx, card);
                        }
                    }
                });
            }
        });
    }
}

fn refresh_library_ui(ui: &MainWindow, st: &AppState, filter: &str) {
    let q = filter.trim().to_ascii_lowercase();
    let cat = ui.get_library_category();
    let items: Vec<Manga> = st
        .db
        .list_library_manga()
        .unwrap_or_default()
        .into_iter()
        .filter(|m| q.is_empty() || m.title.to_ascii_lowercase().contains(&q))
        .filter(|m| match cat {
            1 => {
                let chs = st.db.list_chapters(&m.id).unwrap_or_default();
                chs.iter().any(|c| !c.read && c.last_page_read > 0)
                    || (chs.iter().any(|c| c.read) && chs.iter().any(|c| !c.read))
            }
            2 => {
                let chs = st.db.list_chapters(&m.id).unwrap_or_default();
                !chs.is_empty() && chs.iter().all(|c| c.read)
            }
            3 => m.backend == SourceBackend::Local,
            _ => true,
        })
        .collect();
    set_grid_rows(ui, st, GridTarget::Library, &items);
}

fn refresh_updates_ui(ui: &MainWindow, st: &AppState) {
    let updates = st.db.list_recent_updates(80).unwrap_or_default();
    let rows: Vec<UpdateRow> = updates
        .into_iter()
        .map(|u| {
            let cached = (!u.thumbnail_url.is_empty())
                .then(|| st.cache.get_decoded(&format!("thumb:{}", u.thumbnail_url)))
                .flatten();
            UpdateRow {
                manga_id: u.manga_id.into(),
                manga_title: u.manga_title.into(),
                chapter_id: u.chapter_id.into(),
                chapter_name: u.chapter_name.into(),
                read: u.read,
                has_cover: cached.is_some(),
                cover: cached.map(|d| decoded_to_slint(&d)).unwrap_or_default(),
            }
        })
        .collect();
    ui.set_update_rows(ModelRc::new(VecModel::from(rows)));
}

fn refresh_history_ui(ui: &MainWindow, st: &AppState) {
    let entries = st.db.list_history(80).unwrap_or_default();
    let rows: Vec<HistoryRow> = entries
        .into_iter()
        .map(|h| {
            let cached = (!h.thumbnail_url.is_empty())
                .then(|| st.cache.get_decoded(&format!("thumb:{}", h.thumbnail_url)))
                .flatten();
            HistoryRow {
                manga_id: h.manga_id.into(),
                manga_title: h.manga_title.into(),
                chapter_id: h.chapter_id.into(),
                chapter_name: h.chapter_name.into(),
                has_cover: cached.is_some(),
                cover: cached.map(|d| decoded_to_slint(&d)).unwrap_or_default(),
            }
        })
        .collect();
    ui.set_history_rows(ModelRc::new(VecModel::from(rows)));
}

fn refresh_local_ui(ui: &MainWindow, st: &AppState) {
    let items = st.db.list_local_manga().unwrap_or_default();
    set_grid_rows(ui, st, GridTarget::Local, &items);
}

fn derive_repo_name(url: &str) -> String {
    let stripped = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))
        .unwrap_or(url.trim());
    let mut parts = stripped.split('/').filter(|s| !s.is_empty());
    let host = parts.next().unwrap_or("Mihon Repo");
    if host.contains("githubusercontent") {
        if let (Some(owner), Some(repo)) = (parts.next(), parts.next()) {
            return format!("{owner} / {repo}");
        }
    }
    host.to_string()
}

fn refresh_repos_ui(ui: &MainWindow, st: &AppState) {
    let repos = st.db.list_repos().unwrap_or_default();
    let rows: Vec<RepoEntry> = repos
        .into_iter()
        .map(|(url, name)| RepoEntry {
            url: url.into(),
            name: name.into(),
        })
        .collect();
    ui.set_repo_list(ModelRc::new(VecModel::from(rows)));
}

fn fetch_all_repos_async(weak: slint::Weak<MainWindow>, st: AppState) {
    let repos = st.db.list_repos().unwrap_or_default();
    if repos.is_empty() {
        *st.repo_items.lock().unwrap() = Vec::new();
        st.repo_item_sources.lock().unwrap().clear();
        if let Some(ui) = weak.upgrade() {
            refresh_extensions_ui(&ui, &st, ui.get_ext_filter_input().as_str());
            ui.set_status_text("Belum ada URL repo tersimpan".into());
        }
        return;
    }

    let total_repos = repos.len();
    set_status(&weak, &format!("Memuat {total_repos} repository extension..."));
    let weak_cb = weak.clone();
    let st_bg = st.clone();
    st.rt.spawn(async move {
        let mut join_set = tokio::task::JoinSet::new();
        for (repo_url, _) in repos {
            let http = st_bg.http.clone();
            join_set.spawn(async move {
                let res = repo::fetch_repo_index(&http, &repo_url).await;
                (repo_url, res)
            });
        }

        let mut merged_by_pkg: std::collections::HashMap<String, (String, myreader_core::RepoExtensionItem)> =
            std::collections::HashMap::new();
        let mut ok_repos = 0usize;
        let mut last_err: Option<String> = None;

        while let Some(joined) = join_set.join_next().await {
            if let Ok((repo_url, res)) = joined {
                match res {
                    Ok(items) => {
                        ok_repos += 1;
                        for item in items {
                            let replace = match merged_by_pkg.get(&item.pkg) {
                                None => true,
                                Some((_, existing)) => item.code > existing.code,
                            };
                            if replace {
                                merged_by_pkg.insert(item.pkg.clone(), (repo_url.clone(), item));
                            }
                        }
                    }
                    Err(e) => {
                        last_err = Some(e.to_string());
                    }
                }
            }
        }

        let mut items: Vec<myreader_core::RepoExtensionItem> =
            Vec::with_capacity(merged_by_pkg.len());
        let mut source_map = std::collections::HashMap::with_capacity(merged_by_pkg.len());
        for (pkg, (repo_url, item)) in merged_by_pkg {
            source_map.insert(pkg, repo_url);
            items.push(item);
        }
        items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));

        let total_ext = items.len();
        *st_bg.repo_items.lock().unwrap() = items;
        *st_bg.repo_item_sources.lock().unwrap() = source_map;

        if let Ok(exts) = st_bg
            .host_for(st_bg.default_remote_backend())
            .list_extensions()
            .await
        {
            *st_bg.installed_pkgs.lock().unwrap() = exts
                .into_iter()
                .filter(|e| e.installed)
                .map(|e| e.pkg_name)
                .collect();
        }

        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak_cb.upgrade() {
                refresh_extensions_ui(&ui, &st_bg, ui.get_ext_filter_input().as_str());
                if ok_repos == 0 {
                    if let Some(err) = last_err {
                        ui.set_status_text(format!("Gagal memuat repo: {err}").into());
                    }
                } else {
                    ui.set_status_text(
                        format!("{total_ext} extension dari {ok_repos}/{total_repos} repo").into(),
                    );
                }
            }
        });
    });
}

fn refresh_extensions_ui(ui: &MainWindow, st: &AppState, filter: &str) {
    let q = filter.trim().to_ascii_lowercase();
    let lang_filter = ui.get_ext_lang_filter().to_string();
    let status_filter = ui.get_ext_status_filter();
    let nsfw_filter = ui.get_ext_nsfw_filter();

    let items = st.repo_items.lock().unwrap().clone();
    let installed = st.installed_pkgs.lock().unwrap().clone();
    let filtered: Vec<_> = items
        .into_iter()
        .filter(|e| {
            let is_inst = installed.iter().any(|p| p == &e.pkg);
            let status_ok = match status_filter {
                1 => !is_inst,
                2 => is_inst,
                _ => true,
            };
            if !status_ok {
                return false;
            }
            let nsfw_ok = match nsfw_filter {
                1 => e.nsfw == 0,
                2 => e.nsfw != 0,
                _ => true,
            };
            if !nsfw_ok {
                return false;
            }
            let lang_lower = e.lang.to_ascii_lowercase();
            let lang_ok = match lang_filter.as_str() {
                "" => true,
                "id" | "en" | "all" | "ja" | "ko" => lang_lower == lang_filter,
                "zh" => lang_lower == "zh" || lang_lower.starts_with("zh-"),
                "other" => {
                    !matches!(lang_lower.as_str(), "id" | "en" | "all" | "ja" | "ko")
                        && !lang_lower.starts_with("zh")
                }
                other => lang_lower == other,
            };
            if !lang_ok {
                return false;
            }
            q.is_empty()
                || e.name.to_ascii_lowercase().contains(&q)
                || lang_lower.contains(&q)
                || e.pkg.to_ascii_lowercase().contains(&q)
                || e.sources
                    .iter()
                    .any(|s| s.name.to_ascii_lowercase().contains(&q))
        })
        .take(300)
        .collect();

    let icon_urls: Vec<String> = filtered.iter().map(|e| e.icon_url.clone()).collect();
    let rows: Vec<RepoExtensionRow> = filtered
        .into_iter()
        .map(|e| {
            let is_inst = installed.iter().any(|p| p == &e.pkg);
            let cached = if e.icon_url.is_empty() {
                None
            } else {
                st.cache.get_decoded(&format!("thumb:{}", e.icon_url))
            };
            RepoExtensionRow {
                pkg: e.pkg.into(),
                name: e.name.into(),
                lang: e.lang.into(),
                version: e.version.into(),
                apk: e.apk.into(),
                nsfw: e.nsfw != 0,
                installed: is_inst,
                has_icon: cached.is_some(),
                icon: cached.map(|d| decoded_to_slint(&d)).unwrap_or_default(),
            }
        })
        .collect();
    ui.set_repo_extensions(ModelRc::new(VecModel::from(rows)));

    // Fetch visible extension icons concurrently (cap at first 40 for speed)
    let weak = ui.as_weak();
    for (idx, url) in icon_urls.into_iter().take(40).enumerate() {
        if url.is_empty() || st.cache.get_decoded(&format!("thumb:{url}")).is_some() {
            continue;
        }
        let st_bg = st.clone();
        let weak_bg = weak.clone();
        st.rt.spawn(async move {
            if let Ok(decoded) = st_bg.load_thumbnail(&url).await {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak_bg.upgrade() {
                        let model = ui.get_repo_extensions();
                        if let Some(vm) =
                            model.as_any().downcast_ref::<VecModel<RepoExtensionRow>>()
                            && let Some(mut row) = vm.row_data(idx)
                        {
                            row.has_icon = true;
                            row.icon = decoded_to_slint(&decoded);
                            vm.set_row_data(idx, row);
                        }
                    }
                });
            }
        });
    }
}

fn apply_manga_detail_ui(ui: &MainWindow, st: &AppState, manga: &Manga) {
    let chapters = st.db.list_chapters(&manga.id).unwrap_or_default();
    let rows: Vec<ChapterItem> = chapters.into_iter().map(chapter_to_item).collect();
    ui.set_detail_manga_id(manga.id.clone().into());
    ui.set_detail_title(manga.title.clone().into());
    ui.set_detail_meta(
        format!(
            "Sumber: {}  •  Penulis: {}",
            manga.source_id,
            if manga.author.is_empty() {
                "Tidak diketahui"
            } else {
                &manga.author
            }
        )
        .into(),
    );
    ui.set_detail_description(
        if manga.description.is_empty() {
            "Tidak ada sinopsis.".into()
        } else {
            manga.description.clone().into()
        },
    );
    ui.set_detail_in_library(manga.in_library);
    ui.set_detail_reading_mode(manga.reading_mode.as_i32());
    ui.set_detail_chapters(ModelRc::new(VecModel::from(rows)));

    if let Some(cached) = (!manga.thumbnail_url.is_empty())
        .then(|| st.cache.get_decoded(&format!("thumb:{}", manga.thumbnail_url)))
        .flatten()
    {
        ui.set_detail_has_cover(true);
        ui.set_detail_cover(decoded_to_slint(&cached));
    } else {
        ui.set_detail_has_cover(false);
        if !manga.thumbnail_url.is_empty() {
            let url = manga.thumbnail_url.clone();
            let weak = ui.as_weak();
            let st_bg = st.clone();
            st.rt.spawn(async move {
                if let Ok(decoded) = st_bg.load_thumbnail(&url).await {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak.upgrade() {
                            ui.set_detail_has_cover(true);
                            ui.set_detail_cover(decoded_to_slint(&decoded));
                        }
                    });
                }
            });
        }
    }

    ui.set_detail_open(true);
}

fn manga_to_card(st: &AppState, m: &Manga) -> MangaCard {
    let badge: SharedString = match m.backend {
        SourceBackend::Local => "CBZ".into(),
        SourceBackend::Suwayomi => "EXT".into(),
        SourceBackend::AndroidDex => "DEX".into(),
    };
    let cached = (!m.thumbnail_url.is_empty())
        .then(|| st.cache.get_decoded(&format!("thumb:{}", m.thumbnail_url)))
        .flatten();
    let chapters = st.db.list_chapters(&m.id).unwrap_or_default();
    let total_ch = chapters.len();
    let unread_count = chapters.iter().filter(|c| !c.read).count() as i32;
    let read_ch = chapters.iter().filter(|c| c.read).count();
    let progress_ratio = if total_ch > 0 && read_ch > 0 && read_ch < total_ch {
        (read_ch as f32) / (total_ch as f32)
    } else {
        0.0
    };
    let source_label = st
        .source_names
        .lock()
        .unwrap()
        .get(&m.source_id)
        .cloned()
        .unwrap_or_else(|| {
            if m.source_id == "local" {
                "Lokal".to_string()
            } else if m.source_id.chars().all(|c| c.is_ascii_digit()) {
                "Katalog Online".to_string()
            } else {
                m.source_id.clone()
            }
        });
    MangaCard {
        id: m.id.clone().into(),
        title: m.title.clone().into(),
        subtitle: if !m.author.is_empty() {
            format!("{} • {}", m.author, source_label).into()
        } else {
            source_label.into()
        },
        badge,
        unread_count,
        progress_ratio,
        in_library: m.in_library,
        is_local: m.backend == SourceBackend::Local,
        has_cover: cached.is_some(),
        cover: cached.map(|d| decoded_to_slint(&d)).unwrap_or_default(),
    }
}

fn chapter_to_item(c: Chapter) -> ChapterItem {
    let progress = if c.read {
        "Selesai".to_string()
    } else if c.last_page_read > 0 {
        format!("Page {}", c.last_page_read + 1)
    } else if c.page_count > 0 {
        format!("{} pages", c.page_count)
    } else {
        "Unread".to_string()
    };
    ChapterItem {
        id: c.id.into(),
        name: c.name.into(),
        subtitle: c.url.into(),
        read: c.read,
        progress: progress.into(),
    }
}

fn set_status(weak: &slint::Weak<MainWindow>, msg: &str) {
    let text = msg.to_string();
    let weak = weak.clone();
    let _ = slint::invoke_from_event_loop(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_status_text(text.into());
        }
    });
}
