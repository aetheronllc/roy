//! The desktop shell: window, tray, notifications, and the commands the UI calls.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow, WindowEvent,
    menu::{MenuBuilder, MenuItemBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::{
    engine::{Details, Engine, EngineOptions, Event, Preview, Snapshot, Unfinished, printable},
    feeds::{self, Feeds},
    import::Candidate,
    net, packaged,
    remote::{self, Remote, RemoteView},
    safety::{plain_folder, safe_to_open},
    settings::{Settings, write_private},
    share::Progress,
    update,
};

/// What the system starts Roy with at login.
const HIDDEN: &str = "--hidden";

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
    /// Files being read to share them.
    sharing: Mutex<Option<Arc<Progress>>>,
    /// A newer version, once one is known.
    update: Mutex<Option<String>>,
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

    /// Waits until the engine in use is another one than `old`.
    async fn replaced(&self, old: &Arc<Engine>) {
        let mut rx = self.engine.clone();
        let other = |e: &EngineResult| !matches!(e, Some(Ok(e)) if Arc::ptr_eq(e, old));
        let _ = rx.wait_for(other).await;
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
    defaults: Settings,
    version: &'static str,
    /// From the Microsoft Store, which alone may update it.
    store: bool,
    os: &'static str,
}

#[tauri::command]
async fn boot(app: State<'_, App>) -> Res<Boot> {
    let e = app.engine().await?;
    Ok(Boot {
        settings: e.settings(),
        defaults: Settings::default(),
        version: env!("CARGO_PKG_VERSION"),
        store: packaged::is_packaged(),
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
    let stop = CancellationToken::new();
    if let Some(old) = app.previews.lock().insert(source.clone(), stop.clone()) {
        old.cancel();
    }
    loop {
        let engine = app.engine().await?;
        let (e, wanted) = (engine.clone(), source.clone());
        // Its own task, so that even a crash on a strange torrent ends in an error message.
        let mut job = tokio::spawn(async move { e.preview(&wanted).await });
        tokio::select! {
            r = &mut job => {
                app.previews.lock().remove(&source);
                return r.map_err(|_| "this torrent is damaged".to_string())?.map_err(text);
            }
            // The VPN came or went. Ask again, the new way.
            _ = app.replaced(&engine) => job.abort(),
            _ = stop.cancelled() => {
                job.abort();
                return Err("cancelled".into());
            }
        }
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
async fn conflicts(app: State<'_, App>, hash: String, folder: PathBuf) -> Res<usize> {
    Ok(app.engine().await?.conflicts(&hash, &folder))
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
async fn free_space(folder: PathBuf) -> Option<u64> {
    Engine::free_space(&folder)
}

#[tauri::command]
async fn share(app: State<'_, App>, path: PathBuf) -> Res<usize> {
    let engine = app.engine().await?;
    let progress = Arc::new(Progress::default());
    if let Some(old) = app.sharing.lock().replace(progress.clone()) {
        old.stop.store(true, Ordering::Relaxed);
    }
    engine.share(path, progress).await.map_err(text)
}

/// Bytes read and bytes to read.
#[tauri::command]
fn share_progress(app: State<'_, App>) -> (u64, u64) {
    let g = app.sharing.lock();
    g.as_ref().map_or((0, 0), |p| {
        (
            p.done.load(Ordering::Relaxed),
            p.total.load(Ordering::Relaxed),
        )
    })
}

#[tauri::command]
fn cancel_share(app: State<'_, App>) {
    if let Some(p) = app.sharing.lock().take() {
        p.stop.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
fn new_version(app: State<'_, App>) -> Option<String> {
    app.update.lock().clone()
}

#[tauri::command]
fn open_release_page(handle: AppHandle) -> Res<()> {
    handle
        .opener()
        .open_url(update::PAGE, None::<&str>)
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
async fn start_now(app: State<'_, App>, id: usize) -> Res<()> {
    app.engine().await?.start_now(id).await.map_err(text)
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
async fn set_limits(app: State<'_, App>, id: usize, down: u32, up: u32) -> Res<()> {
    app.engine().await?.set_limits(id, down, up).map_err(text)
}

#[tauri::command]
async fn set_trackers(app: State<'_, App>, id: usize, trackers: Vec<String>) -> Res<()> {
    let e = app.engine().await?;
    e.set_trackers(id, trackers).await.map_err(text)
}

#[tauri::command]
async fn recheck(app: State<'_, App>, id: usize) -> Res<()> {
    app.engine().await?.recheck(id).await.map_err(text)
}

#[tauri::command]
async fn move_to(app: State<'_, App>, id: usize, folder: PathBuf) -> Res<()> {
    app.engine().await?.move_to(id, &folder).map_err(text)
}

#[tauri::command]
async fn cancel_move(app: State<'_, App>, id: usize) -> Res<()> {
    app.engine().await?.cancel_move(id).map_err(text)
}

#[tauri::command]
async fn set_settings(app: State<'_, App>, settings: Settings) -> Res<()> {
    let change = |s: &mut Settings| {
        // The clock may have switched it while this was on its way.
        let slow = s.slow;
        *s = Settings { slow, ..settings };
    };
    app.engine().await?.change_settings(change).map_err(text)
}

#[tauri::command]
async fn set_slow(app: State<'_, App>, on: bool) -> Res<()> {
    app.engine().await?.set_slow(on).map_err(text)
}

#[tauri::command]
async fn look_for_others(app: State<'_, App>, folder: Option<PathBuf>) -> Res<Vec<Candidate>> {
    app.engine()
        .await?
        .look_for_others(folder)
        .await
        .map_err(text)
}

#[tauri::command]
async fn import(app: State<'_, App>, key: usize) -> Res<usize> {
    app.engine().await?.import(key).await.map_err(text)
}

#[tauri::command]
fn feeds(feeds: State<'_, Arc<Feeds>>) -> Vec<feeds::View> {
    feeds.view()
}

#[tauri::command]
async fn add_feed(app: State<'_, App>, feeds: State<'_, Arc<Feeds>>, url: String) -> Res<()> {
    let engine = app.engine().await?;
    feeds.add(&engine, &url).await.map_err(text)
}

#[tauri::command]
async fn change_feed(
    handle: AppHandle,
    app: State<'_, App>,
    feeds: State<'_, Arc<Feeds>>,
    url: String,
    change: feeds::Change,
) -> Res<()> {
    feeds.change(&url, change).map_err(text)?;
    feeds.take_new(&app.engine().await?, &url, feed_news(&handle));
    Ok(())
}

#[tauri::command]
fn remove_feed(feeds: State<'_, Arc<Feeds>>, url: String) -> Res<()> {
    feeds.remove(&url).map_err(text)
}

#[tauri::command]
async fn check_feeds(
    handle: AppHandle,
    app: State<'_, App>,
    feeds: State<'_, Arc<Feeds>>,
) -> Res<()> {
    feeds.check(&app.engine().await?, feed_news(&handle)).await;
    Ok(())
}

#[tauri::command]
fn remote(remote: State<'_, Arc<Remote>>) -> RemoteView {
    remote.view()
}

#[tauri::command]
async fn set_remote(remote: State<'_, Arc<Remote>>, on: bool) -> Res<RemoteView> {
    remote.set(on).await.map_err(text)?;
    Ok(remote.view())
}

#[tauri::command]
async fn renew_remote(remote: State<'_, Arc<Remote>>) -> Res<RemoteView> {
    remote.renew().await.map_err(text)?;
    Ok(remote.view())
}

/// Interfaces a VPN could be behind.
#[tauri::command]
async fn links() -> Vec<net::Link> {
    net::links()
}

#[tauri::command]
async fn check_proxy(settings: Settings) -> Res<()> {
    net::check_proxy(&settings).await.map_err(text)
}

#[tauri::command]
fn starts_at_login(handle: AppHandle) -> bool {
    if packaged::is_packaged() {
        return packaged::starts_at_login();
    }
    handle.autolaunch().is_enabled().unwrap_or(false)
}

#[tauri::command]
fn start_at_login(handle: AppHandle, on: bool) -> Res<()> {
    if packaged::is_packaged() {
        return packaged::start_at_login(on).map_err(text);
    }
    let auto = handle.autolaunch();
    if on { auto.enable() } else { auto.disable() }.map_err(text)
}

#[tauri::command]
async fn reveal(handle: AppHandle, app: State<'_, App>, id: usize) -> Res<()> {
    let engine = app.engine().await?;
    let path = engine.location(id).map_err(text)?;
    if !path.exists() {
        return Err("the files are no longer there".into());
    }
    // From there the user can start anything, even before the whole torrent is done.
    engine.mark_downloaded(id);
    if path.is_dir() && plain_folder(&path) {
        return handle
            .opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(text);
    }
    show_in_folder(&handle, &path)
}

/// Through the system: web views refuse to copy unless it happens right on a click.
#[tauri::command]
fn copy_text(handle: AppHandle, text: String) -> Res<()> {
    handle.clipboard().write_text(text).map_err(self::text)
}

/// Opens a finished file, or plays one that is still downloading.
#[tauri::command]
async fn open_file(handle: AppHandle, app: State<'_, App>, id: usize, file: usize) -> Res<()> {
    let e = app.engine().await?;
    let (path, complete) = e.file(id, file).map_err(text)?;
    if complete {
        // A torrent comes from strangers: never launch a program from it on a click.
        if !safe_to_open(&path) {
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
    let dir = match packaged::shared_cache() {
        Some(d) if packaged::is_packaged() => d,
        _ => handle.path().app_cache_dir().map_err(text)?,
    };
    std::fs::create_dir_all(&dir).map_err(text)?;
    let list = dir.join("play.m3u8");
    // Private: the address inside gives access to the file.
    write_private(&list, playlist(&path, &url).as_bytes()).map_err(text)?;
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
    if cfg!(target_os = "macos") || packaged::is_packaged() {
        return None;
    }
    Some(handle.deep_link().is_registered("magnet").unwrap_or(false))
}

#[tauri::command]
fn take_magnet_links(handle: AppHandle) -> Res<()> {
    handle.deep_link().register("magnet").map_err(text)
}

#[tauri::command]
fn ready(window: WebviewWindow, app: State<'_, App>) -> Res<()> {
    // Started together with the computer: wait in the tray. Without a tray there would be
    // no way to get to the window.
    let hidden = std::env::args().any(|a| a == HIDDEN) || packaged::started_at_login();
    if hidden && app.has_tray.load(Ordering::Relaxed) {
        tracing::info!("started in the tray");
        return Ok(());
    }
    window
        .show()
        .and_then(|_| window.set_focus())
        .map_err(text)?;
    tracing::info!("window shown"); // scripts/smoke.sh looks for this
    Ok(())
}

// ---- helpers ----

fn show_in_folder(handle: &AppHandle, path: &Path) -> Res<()> {
    handle.opener().reveal_item_in_dir(path).map_err(text)
}

/// A name with a line break in it must not add lines of its own to the playlist.
fn playlist(path: &Path, url: &str) -> String {
    let name = printable(&path.file_name().unwrap_or_default().to_string_lossy());
    format!("#EXTM3U\n#EXTINF:-1,{name}\n{url}\n")
}

/// The window shows Roy's own pages and nothing else, whatever gets dropped or clicked.
fn stay_home() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri::plugin::Builder::new("stay-home")
        .on_navigation(|_, url| is_home(url))
        .build()
}

fn is_home(url: &tauri::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    match url.scheme() {
        "tauri" => host == "localhost",
        "http" | "https" if host == "tauri.localhost" => true,
        "http" => cfg!(debug_assertions) && host == "localhost" && url.port() == Some(5173),
        _ => false,
    }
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
///
/// A web page can start Roy with a magnet link of its choosing. If a quote in it ever broke
/// the command line apart, the rest must not turn into files to open, so a link comes alone.
fn sources_from_args(args: &[String], cwd: &Path) -> Vec<String> {
    let args = args.get(1..).unwrap_or_default();
    if let Some(link) = args
        .iter()
        .find(|a| a.to_lowercase().starts_with("magnet:"))
    {
        return vec![link.clone()];
    }
    args.iter()
        .filter_map(|a| {
            let lower = a.to_lowercase();
            if lower.starts_with("file://") {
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
///
/// Returns when the settings or the VPN changed so that the engine has to start anew.
async fn ticker(handle: &AppHandle, engine: &Arc<Engine>) {
    let mut ticks = 0u32;
    let mut awake = None;
    while !engine.outdated() {
        let visible = handle
            .get_webview_window("main")
            .is_some_and(|w| w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false));
        let t = jiff::ZonedDateTime::now();
        engine.follow_clock(t.hour() as u16 * 60 + t.minute() as u16);
        let snap = engine.snapshot();
        for event in engine.tick(&snap).await {
            let (title, body) = match event {
                Event::Finished { name, .. } if engine.settings().notify => {
                    (handle.state::<App>().labels.lock().finished.clone(), name)
                }
                Event::Finished { .. } => continue,
                Event::Trouble { name, error } => {
                    let _ = handle.emit("trouble", (&name, &error));
                    if visible {
                        continue;
                    }
                    (name, error)
                }
            };
            notify(handle, &title, &body);
        }
        if visible {
            let _ = handle.emit("tick", &snap);
        }
        let busy = engine.settings().stay_awake && !snap.blocked && snap.down > 0;
        // A pause between two peers is not the end: let go only after a quiet minute.
        match &mut awake {
            None if busy => awake = stay_awake().map(|a| (a, Instant::now())),
            Some((_, last)) if busy => *last = Instant::now(),
            Some((_, last)) if last.elapsed() > Duration::from_secs(60) => awake = None,
            _ => {}
        }
        ticks += 1;
        if ticks.is_multiple_of(60) {
            engine.save_meta();
        }
        tokio::time::sleep(Duration::from_millis(if visible { 500 } else { 3000 })).await;
    }
}

fn notify(handle: &AppHandle, title: &str, body: &str) {
    let shown = match packaged::is_packaged() {
        true => packaged::notify(title, body),
        false => {
            let n = handle.notification().builder();
            n.title(title).body(body).show().map_err(Into::into)
        }
    };
    if let Err(e) = shown {
        tracing::info!("no notification: {e:#}");
    }
}

/// The computer does not fall asleep until this is dropped. The screen still goes dark.
fn stay_awake() -> Option<keepawake::KeepAwake> {
    keepawake::Builder::default()
        .idle(true)
        .reason("Downloading")
        .app_name("Roy")
        .app_reverse_domain("uz.aetheron.roy")
        .create()
        .inspect_err(|e| tracing::info!("cannot keep the computer awake: {e}"))
        .ok()
}

/// Runs the engine, and starts it again whenever it has to go out another way.
async fn run_engine(handle: AppHandle, tx: watch::Sender<EngineResult>, opts: EngineOptions) {
    let mut unfinished = Unfinished::default();
    loop {
        match Engine::start(opts.clone()).await {
            Ok(engine) => {
                tracing::info!("the engine runs: {:?}", engine.route());
                engine.take_over(std::mem::take(&mut unfinished));
                let _ = tx.send(Some(Ok(engine.clone())));
                ticker(&handle, &engine).await;
                tracing::info!("the settings or the network changed, starting the engine anew");
                let _ = tx.send(None); // commands wait for the next one
                engine.stop().await;
                unfinished = engine.leave();
            }
            Err(e) => {
                tracing::error!("engine did not start: {e:#}");
                let _ = tx.send(Some(Err(text(e))));
                // Keep the channel open so the UI can read the error.
                std::future::pending::<()>().await;
            }
        }
    }
}

/// Looks for a newer version soon after the start and then twice a day.
async fn watch_updates(handle: AppHandle) {
    tokio::time::sleep(Duration::from_secs(10)).await;
    loop {
        let engine = handle.state::<App>().engine().await;
        if let Ok(e) = engine
            && e.settings().check_updates
            && !packaged::is_packaged()
            && let Ok(client) = e.route().client()
        {
            match update::check(&client).await {
                Ok(Some(v)) => {
                    *handle.state::<App>().update.lock() = Some(v);
                    let _ = handle.emit("update", ());
                }
                Ok(None) => {}
                Err(e) => tracing::info!("no answer about updates: {e:#}"),
            }
        }
        tokio::time::sleep(Duration::from_secs(12 * 3600)).await;
    }
}

fn feed_news(handle: &AppHandle) -> impl Fn() + Clone + Send + 'static {
    let handle = handle.clone();
    move || {
        let _ = handle.emit("feeds", ());
    }
}

/// Looks at the subscriptions soon after the start and then a few times an hour.
async fn watch_feeds(handle: AppHandle, feeds: Arc<Feeds>) {
    tokio::time::sleep(Duration::from_secs(5)).await;
    loop {
        if !feeds.is_empty()
            && let Ok(engine) = handle.state::<App>().engine().await
            && !engine.blocked()
        {
            feeds.check(&engine, feed_news(&handle)).await;
        }
        tokio::time::sleep(feeds::EVERY).await;
    }
}

/// Keeps the page for phones at the address the computer has now.
async fn watch_remote(remote: Arc<Remote>) {
    loop {
        remote.follow().await;
        tokio::time::sleep(Duration::from_secs(10)).await;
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
        .plugin(stay_home())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec![HIDDEN]),
        ))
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
            sharing: Default::default(),
            update: Default::default(),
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
            conflicts,
            free_space,
            share,
            share_progress,
            cancel_share,
            new_version,
            open_release_page,
            add,
            set_paused,
            start_now,
            set_all_paused,
            remove,
            select_files,
            set_limits,
            set_trackers,
            recheck,
            move_to,
            cancel_move,
            set_settings,
            set_slow,
            look_for_others,
            import,
            feeds,
            add_feed,
            change_feed,
            remove_feed,
            check_feeds,
            remote,
            set_remote,
            renew_remote,
            links,
            check_proxy,
            starts_at_login,
            start_at_login,
            reveal,
            copy_text,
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
            tauri::async_runtime::spawn(run_engine(handle.clone(), tx, opts));
            let data = handle.path().app_data_dir()?;
            let feeds = Arc::new(Feeds::load(data.join("feeds.json")));
            app.manage(feeds.clone());
            let h = handle.clone();
            let ask = Arc::new(move || h.state::<App>().engine_now());
            let remote = Remote::new(data.join("remote.json"), ask, remote::home_addresses);
            app.manage(remote.clone());
            tauri::async_runtime::spawn(watch_feeds(handle.clone(), feeds));
            tauri::async_runtime::spawn(watch_remote(remote));
            tauri::async_runtime::spawn(watch_updates(handle));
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

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_sources_from_arguments() {
        let cwd = std::env::temp_dir();
        assert_eq!(
            sources_from_args(
                &args(&["roy", "--flag", "My Film.TORRENT", "notes.txt"]),
                &cwd
            ),
            [cwd.join("My Film.TORRENT").to_string_lossy()]
        );
        assert_eq!(
            sources_from_args(
                &args(&["roy", "MAGNET:?xt=1", r"\\evil\share\a.torrent"]),
                &cwd
            ),
            ["MAGNET:?xt=1"]
        );
        assert!(sources_from_args(&[], &cwd).is_empty());
    }

    #[test]
    fn opens_only_what_cannot_run() {
        for no in [
            "setup.EXE",
            "a.lnk",
            "film.mkv.scr",
            "README",
            "a.exe.",
            "a.exe ",
            "a.exe. .",
            "page.html",
            "a.desktop",
            "a.mkv.url",
            "doc.docm",
            "x.settingcontent-ms",
            "mkv",
        ] {
            assert!(!safe_to_open(Path::new(no)), "{no}");
        }
        for yes in ["film.mkv", "Song.FLAC", "book.pdf", "art.jpg", "a.b.srt"] {
            assert!(safe_to_open(Path::new(yes)), "{yes}");
        }
    }

    #[test]
    fn folders_that_are_more_than_folders() {
        assert!(plain_folder(Path::new("/d/Holiday")));
        assert!(!plain_folder(Path::new(
            "/d/Film.{21EC2020-3AEA-1069-A2DD-08002B30309D}"
        )));
        assert_eq!(
            plain_folder(Path::new("/d/Film.app")),
            !cfg!(target_os = "macos")
        );
    }

    #[test]
    fn playlist_has_three_lines() {
        let p = playlist(
            Path::new("a\nfile:///etc/passwd\r\n.mkv"),
            "http://127.0.0.1:1/t/0/0/a",
        );
        assert_eq!(p.lines().count(), 3, "{p}");
        assert!(p.lines().nth(2).unwrap().starts_with("http://127.0.0.1"));
    }

    #[cfg(unix)]
    #[test]
    fn playlist_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("play.m3u8");
        std::fs::write(&p, "old and readable").unwrap();
        write_private(&p, b"x").unwrap();
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn stays_home() {
        for (url, ok) in [
            ("tauri://localhost/", true),
            ("http://tauri.localhost/", true),
            ("https://example.com/", false),
            ("http://tauri.localhost.evil.com/", false),
            ("file:///etc/passwd", false),
            ("data:text/html,x", false),
            ("tauri://evil/", false),
        ] {
            assert_eq!(is_home(&url.parse().unwrap()), ok, "{url}");
        }
    }
}
