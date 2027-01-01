//! The desktop shell: window, tray, notifications, and the commands the UI calls.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow, WindowEvent,
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{Details, Engine, EngineOptions, Event, Preview, Snapshot},
    settings::Settings,
};

type Res<T> = Result<T, String>;
type EngineResult = Option<Result<Arc<Engine>, String>>;

fn text(e: impl Into<anyhow::Error>) -> String {
    format!("{:#}", e.into())
}

struct App {
    engine: watch::Receiver<EngineResult>,
    /// Links and files the system asked us to open, until the UI picks them up.
    opened: Mutex<Vec<String>>,
    /// Previews still waiting for peers, by source.
    previews: Mutex<HashMap<String, CancellationToken>>,
    labels: Mutex<Labels>,
    has_tray: AtomicBool,
}

impl App {
    /// Waits for the engine, which starts in the background so the window shows at once.
    async fn engine(&self) -> Res<Arc<Engine>> {
        let mut rx = self.engine.clone();
        let r = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|e| e.to_string())?;
        r.clone().expect("waited for it")
    }

    fn engine_now(&self) -> Option<Arc<Engine>> {
        self.engine.borrow().clone()?.ok()
    }
}

/// Texts shown outside the web view. The UI owns the translations and sends them here.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Labels {
    show: String,
    pause_all: String,
    resume_all: String,
    quit: String,
    finished: String,
}

impl Default for Labels {
    fn default() -> Self {
        Self {
            show: "Open Roy".into(),
            pause_all: "Pause all".into(),
            resume_all: "Resume all".into(),
            quit: "Quit".into(),
            finished: "Download finished".into(),
        }
    }
}

// ---- commands ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Boot {
    settings: Settings,
    version: &'static str,
    port: Option<u16>,
    os: &'static str,
}

#[tauri::command]
async fn boot(app: State<'_, App>) -> Res<Boot> {
    let e = app.engine().await?;
    Ok(Boot {
        settings: e.settings(),
        version: env!("CARGO_PKG_VERSION"),
        port: e.listen_port(),
        os: std::env::consts::OS,
    })
}

#[tauri::command]
async fn snapshot(app: State<'_, App>) -> Res<Snapshot> {
    Ok(app.engine().await?.snapshot())
}

#[tauri::command]
async fn details(app: State<'_, App>, id: usize) -> Res<Details> {
    app.engine().await?.details(id).map_err(text)
}

#[tauri::command]
fn take_opened(app: State<'_, App>) -> Vec<String> {
    std::mem::take(&mut *app.opened.lock())
}

#[tauri::command]
async fn preview(app: State<'_, App>, source: String) -> Res<Preview> {
    let engine = app.engine().await?;
    let stop = CancellationToken::new();
    if let Some(old) = app.previews.lock().insert(source.clone(), stop.clone()) {
        old.cancel();
    }
    tokio::select! {
        r = engine.preview(&source) => {
            app.previews.lock().remove(&source);
            r.map_err(text)
        }
        _ = stop.cancelled() => Err("cancelled".into()),
    }
}

#[tauri::command]
fn cancel_preview(app: State<'_, App>, source: String) {
    if let Some(stop) = app.previews.lock().remove(&source) {
        stop.cancel();
    }
}

#[tauri::command]
async fn forget_preview(app: State<'_, App>, hash: String) -> Res<()> {
    app.engine().await?.forget_preview(&hash);
    Ok(())
}

#[tauri::command]
async fn add(
    app: State<'_, App>,
    hash: String,
    folder: PathBuf,
    only_files: Option<Vec<usize>>,
    paused: bool,
) -> Res<usize> {
    app.engine()
        .await?
        .add(&hash, &folder, only_files, paused)
        .await
        .map_err(text)
}

#[tauri::command]
async fn set_paused(app: State<'_, App>, id: usize, paused: bool) -> Res<()> {
    let e = app.engine().await?;
    if paused {
        e.pause(id).await
    } else {
        e.resume(id).await
    }
    .map_err(text)
}

#[tauri::command]
async fn set_all_paused(app: State<'_, App>, paused: bool) -> Res<()> {
    app.engine().await?.set_all_paused(paused).await;
    Ok(())
}

#[tauri::command]
async fn remove(app: State<'_, App>, id: usize, delete_files: bool) -> Res<()> {
    app.engine()
        .await?
        .remove(id, delete_files)
        .await
        .map_err(text)
}

#[tauri::command]
async fn select_files(app: State<'_, App>, id: usize, files: HashSet<usize>) -> Res<()> {
    app.engine()
        .await?
        .select_files(id, files)
        .await
        .map_err(text)
}

#[tauri::command]
async fn set_settings(app: State<'_, App>, settings: Settings) -> Res<()> {
    app.engine().await?.set_settings(settings).map_err(text)
}

#[tauri::command]
async fn reveal(handle: AppHandle, app: State<'_, App>, id: usize) -> Res<()> {
    let path = app.engine().await?.location(id).map_err(text)?;
    show_in_folder(&handle, &path)
}

/// Opens a finished file, or plays one that is still downloading.
#[tauri::command]
async fn open_file(handle: AppHandle, app: State<'_, App>, id: usize, file: usize) -> Res<()> {
    let e = app.engine().await?;
    let (path, complete) = e.file(id, file).map_err(text)?;
    if complete {
        // A torrent comes from strangers: never launch a program from it on a click.
        if runs_code(&path) {
            return show_in_folder(&handle, &path);
        }
        return handle
            .opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(text);
    }
    let url = e.stream_url(id, file).await.map_err(text)?;
    // A playlist opens in whatever player the system has for video, unlike a bare URL,
    // which would open in the browser.
    let dir = handle.path().app_cache_dir().map_err(text)?;
    std::fs::create_dir_all(&dir).map_err(text)?;
    let list = dir.join("play.m3u8");
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    std::fs::write(&list, format!("#EXTM3U\n#EXTINF:-1,{name}\n{url}\n")).map_err(text)?;
    handle
        .opener()
        .open_path(list.to_string_lossy(), None::<&str>)
        .map_err(text)
}

#[tauri::command]
async fn stream_url(app: State<'_, App>, id: usize, file: usize) -> Res<String> {
    app.engine().await?.stream_url(id, file).await.map_err(text)
}

#[tauri::command]
fn set_labels(handle: AppHandle, app: State<'_, App>, labels: Labels) -> Res<()> {
    *app.labels.lock() = labels.clone();
    if let Some(tray) = handle.tray_by_id("main") {
        tray.set_menu(Some(tray_menu(&handle, &labels).map_err(text)?))
            .map_err(text)?;
    }
    Ok(())
}

/// Whether magnet links open in Roy. None where only the installer can decide (macOS).
#[tauri::command]
fn magnet_handler(handle: AppHandle) -> Option<bool> {
    if cfg!(target_os = "macos") {
        return None;
    }
    Some(handle.deep_link().is_registered("magnet").unwrap_or(false))
}

#[tauri::command]
fn take_magnet_links(handle: AppHandle) -> Res<()> {
    handle.deep_link().register("magnet").map_err(text)
}

#[tauri::command]
fn ready(window: WebviewWindow) -> Res<()> {
    window.show().and_then(|_| window.set_focus()).map_err(text)
}

// ---- helpers ----

fn show_in_folder(handle: &AppHandle, path: &Path) -> Res<()> {
    handle.opener().reveal_item_in_dir(path).map_err(text)
}

fn runs_code(path: &Path) -> bool {
    const RISKY: &[&str] = &[
        "app", "appimage", "apk", "bat", "chm", "cmd", "com", "command", "cpl", "deb", "desktop",
        "dmg", "exe", "hta", "iso", "img", "jar", "js", "jse", "lnk", "msc", "msi", "msix", "pif",
        "pkg", "ps1", "py", "reg", "rpm", "scr", "sh", "terminal", "url", "vbe", "vbs", "wsf",
        "xll", "docm", "xlsm", "pptm", "run", "bin", "inf", "workflow", "webloc", "vhd", "vhdx",
    ];
    let Some(ext) = path.extension() else {
        return true;
    };
    RISKY.contains(&ext.to_string_lossy().to_lowercase().as_str())
}

fn show_window(handle: &AppHandle) {
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Queue things to open and wake the UI.
fn open_sources(handle: &AppHandle, sources: impl IntoIterator<Item = String>) {
    let app = handle.state::<App>();
    let mut q = app.opened.lock();
    let before = q.len();
    for s in sources {
        if !q.contains(&s) {
            q.push(s);
        }
    }
    if q.len() > before {
        drop(q);
        let _ = handle.emit("opened", ());
    }
}

/// Picks magnet links and .torrent files out of command line arguments.
fn sources_from_args(args: &[String], cwd: &Path) -> Vec<String> {
    args.iter()
        .skip(1)
        .filter_map(|a| {
            let lower = a.to_lowercase();
            if lower.starts_with("magnet:") {
                Some(a.clone())
            } else if lower.starts_with("file://") {
                tauri::Url::parse(a).ok().and_then(|u| source_from_url(&u))
            } else if lower.ends_with(".torrent") {
                // join() keeps absolute paths as they are.
                Some(cwd.join(a).to_string_lossy().into_owned())
            } else {
                None
            }
        })
        .collect()
}

fn source_from_url(u: &tauri::Url) -> Option<String> {
    match u.scheme() {
        "magnet" => Some(u.to_string()),
        "file" => u
            .to_file_path()
            .ok()
            .map(|p| p.to_string_lossy().into_owned()),
        _ => None,
    }
}

fn tray_menu(handle: &AppHandle, l: &Labels) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    let item = |id: &str, text: &str| MenuItemBuilder::with_id(id, text).build(handle);
    MenuBuilder::new(handle)
        .item(&item("show", &l.show)?)
        .separator()
        .item(&item("pause", &l.pause_all)?)
        .item(&item("resume", &l.resume_all)?)
        .separator()
        .item(&item("quit", &l.quit)?)
        .build()
}

fn build_tray(handle: &AppHandle) -> tauri::Result<()> {
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Roy")
        .menu(&tray_menu(handle, &Labels::default())?)
        .show_menu_on_left_click(false)
        .on_menu_event(|handle, e| match e.id().as_ref() {
            "show" => show_window(handle),
            "quit" => handle.exit(0),
            id @ ("pause" | "resume") => {
                let paused = id == "pause";
                let engine = handle.state::<App>().engine_now();
                tauri::async_runtime::spawn(async move {
                    if let Some(e) = engine {
                        e.set_all_paused(paused).await;
                    }
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = handle.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(handle)?;
    Ok(())
}

/// Sends the list to the UI twice a second while someone can see it, and slows right
/// down when nobody can.
async fn ticker(handle: AppHandle, engine: Arc<Engine>) {
    let mut ticks = 0u32;
    loop {
        let visible = handle
            .get_webview_window("main")
            .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false));
        let snap = engine.snapshot();
        for Event::Finished { name, .. } in engine.tick(&snap).await {
            if engine.settings().notify {
                let title = handle.state::<App>().labels.lock().finished.clone();
                let _ = handle
                    .notification()
                    .builder()
                    .title(title)
                    .body(name)
                    .show();
            }
        }
        if visible {
            let _ = handle.emit("tick", &snap);
        }
        ticks += 1;
        if ticks.is_multiple_of(60) {
            engine.save_meta();
        }
        tokio::time::sleep(Duration::from_millis(if visible { 500 } else { 3000 })).await;
    }
}

fn engine_options(handle: &AppHandle) -> anyhow::Result<EngineOptions> {
    let paths = handle.path();
    Ok(EngineOptions {
        data_dir: paths.app_data_dir()?,
        default_folder: paths.download_dir().or_else(|_| paths.home_dir())?,
        public_network: true,
    })
}

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .init();
    let _ = librqbit::try_increase_nofile_limit();

    let (tx, rx) = watch::channel(None);
    let app = tauri::Builder::default()
        // Must be first: a second copy hands its arguments over and quits.
        .plugin(tauri_plugin_single_instance::init(|handle, args, cwd| {
            open_sources(handle, sources_from_args(&args, Path::new(&cwd)));
            show_window(handle);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_window_state::Builder::new()
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::all()
                        - tauri_plugin_window_state::StateFlags::VISIBLE,
                )
                .build(),
        )
        .manage(App {
            engine: rx,
            opened: Default::default(),
            previews: Default::default(),
            labels: Default::default(),
            has_tray: AtomicBool::new(false),
        })
        .invoke_handler(tauri::generate_handler![
            boot,
            snapshot,
            details,
            take_opened,
            preview,
            cancel_preview,
            forget_preview,
            add,
            set_paused,
            set_all_paused,
            remove,
            select_files,
            set_settings,
            reveal,
            open_file,
            stream_url,
            set_labels,
            magnet_handler,
            take_magnet_links,
            ready,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            let args: Vec<String> = std::env::args().collect();
            let cwd = std::env::current_dir().unwrap_or_default();
            open_sources(&handle, sources_from_args(&args, &cwd));
            let h = handle.clone();
            app.deep_link().on_open_url(move |e| {
                open_sources(&h, e.urls().iter().filter_map(source_from_url));
                show_window(&h);
            });

            match build_tray(&handle) {
                Ok(()) => handle
                    .state::<App>()
                    .has_tray
                    .store(true, Ordering::Relaxed),
                Err(e) => tracing::warn!("no tray icon: {e}"),
            }

            let opts = engine_options(&handle)?;
            tauri::async_runtime::spawn(async move {
                match Engine::start(opts).await {
                    Ok(engine) => {
                        let _ = tx.send(Some(Ok(engine.clone())));
                        ticker(handle, engine).await;
                    }
                    Err(e) => {
                        tracing::error!("engine did not start: {e:#}");
                        let _ = tx.send(Some(Err(text(e))));
                        // Keep the channel open so the UI can read the error.
                        std::future::pending::<()>().await;
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.state::<App>();
                let keep = app.engine_now().is_some_and(|e| e.settings().keep_in_tray)
                    && (app.has_tray.load(Ordering::Relaxed) || cfg!(target_os = "macos"));
                if keep {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while starting Roy");

    app.run(|handle, event| match event {
        RunEvent::Exit => {
            if let Some(e) = handle.state::<App>().engine_now() {
                tauri::async_runtime::block_on(async {
                    let _ = tokio::time::timeout(Duration::from_secs(5), e.stop()).await;
                });
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(handle),
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            open_sources(handle, urls.iter().filter_map(source_from_url));
            show_window(handle);
        }
        _ => {}
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_sources_from_arguments() {
        let args = [
            "roy",
            "--flag",
            "MAGNET:?xt=1",
            "My Film.TORRENT",
            "notes.txt",
        ]
        .map(String::from);
        let cwd = std::env::temp_dir();
        assert_eq!(
            sources_from_args(&args, &cwd),
            [
                "MAGNET:?xt=1".to_string(),
                cwd.join("My Film.TORRENT").to_string_lossy().into()
            ]
        );
    }

    #[test]
    fn never_launches_programs() {
        for risky in ["setup.EXE", "a.lnk", "film.mkv.scr", "README"] {
            assert!(runs_code(Path::new(risky)), "{risky}");
        }
        for fine in ["film.mkv", "song.flac", "book.pdf", "art.jpg"] {
            assert!(!runs_code(Path::new(fine)), "{fine}");
        }
    }
}
