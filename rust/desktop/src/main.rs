#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod linux;
mod locale;
#[cfg(target_os = "macos")]
mod macos;
mod nuvio;
mod updates;
#[cfg(any(windows, test))]
mod windows_panel;

use reelsignal_core::engine::{Action, Engine, Handle, Snapshot};
use std::time::Duration;
#[cfg(not(target_os = "macos"))]
use std::time::Instant;
#[cfg(windows)]
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
#[cfg(not(target_os = "macos"))]
use tauri::{PhysicalPosition, WindowEvent, image::Image};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;
use url::Url;

#[derive(Default)]
struct Presentation {
    generation: u32,
    pending: Option<u32>,
    visible: bool,
}

impl Presentation {
    fn set_visible(&mut self, visible: bool) -> bool {
        // Native focus changes and close callbacks can both dismiss the same
        // panel. Only start or stop webview polling on a real transition.
        std::mem::replace(&mut self.visible, visible) != visible
    }
}

fn prepare_panel(window: &tauri::WebviewWindow, toggle: bool) {
    let state = window.state::<std::sync::Mutex<Presentation>>();
    let mut state = state.lock().unwrap();
    if state.pending.is_some() {
        if toggle {
            state.pending = None;
        }
        return;
    }
    state.generation = state.generation.wrapping_add(1);
    state.pending = Some(state.generation);
    drop(state);
    send_open_request(window);
}

fn send_open_request(window: &tauri::WebviewWindow) {
    let request = window
        .state::<std::sync::Mutex<Presentation>>()
        .lock()
        .unwrap()
        .pending;
    if let Some(request) = request {
        let _ = window.eval(format!("window.reelSignalPrepareOpen?.({request})"));
    }
}

fn notify_panel_visibility(window: &tauri::WebviewWindow, visible: bool) {
    let state = window.state::<std::sync::Mutex<Presentation>>();
    if state.lock().unwrap().set_visible(visible) {
        let _ = window.eval(format!("window.reelSignalPanelVisibility?.({visible})"));
    }
}

#[cfg(test)]
#[test]
fn hidden_tray_events_never_restart_webview_polling() {
    let mut panel = Presentation::default();
    let delivered: Vec<_> = [false, false, true, true, false, false, false, true]
        .into_iter()
        .filter(|visible| panel.set_visible(*visible))
        .collect();
    assert_eq!(delivered, [true, false, true]);
}

fn cancel_open(window: &tauri::WebviewWindow) {
    window
        .state::<std::sync::Mutex<Presentation>>()
        .lock()
        .unwrap()
        .pending = None;
    notify_panel_visibility(window, false);
}

#[tauri::command]
async fn discover_media_servers(
    engine: tauri::State<'_, Handle>,
    source: reelsignal_core::Source,
) -> Result<Vec<reelsignal_core::providers::discovery::Server>, String> {
    require_live_connections(&engine)?;
    Ok(reelsignal_core::providers::discovery::discover(source).await)
}

fn require_live_connections(engine: &Handle) -> Result<(), String> {
    if engine.snapshot().demo {
        return Err("Connections are unavailable in the preview.".into());
    }
    Ok(())
}

#[tauri::command]
fn native_glass_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        let workspace = objc2_app_kit::NSWorkspace::sharedWorkspace();
        !workspace.accessibilityDisplayShouldReduceTransparency()
            && !workspace.accessibilityDisplayShouldIncreaseContrast()
    }
    #[cfg(not(target_os = "macos"))]
    false
}

#[tauri::command]
fn panel_ready(window: tauri::WebviewWindow) {
    send_open_request(&window);
}

#[tauri::command]
fn present_panel(window: tauri::WebviewWindow, request: u32, height: u32) {
    let app = window.app_handle().clone();
    let _ = app.run_on_main_thread(move || {
        let state = window.state::<std::sync::Mutex<Presentation>>();
        let mut state = state.lock().unwrap();
        if state.pending != Some(request) {
            return;
        }
        state.pending = None;
        drop(state);
        let height = height.clamp(125, 560);
        #[cfg(target_os = "macos")]
        macos::present(height);
        #[cfg(target_os = "linux")]
        {
            use gtk::prelude::WidgetExt;
            let panel = window.state::<Panel>();
            if let Ok(gtk) = window.gtk_window() {
                let anchor = *panel.anchor.lock().unwrap();
                linux::panel::present(&gtk, linux_point(anchor), height as i32);
                notify_panel_visibility(&window, gtk.is_visible());
            }
        }
        #[cfg(windows)]
        {
            let anchor = *window.state::<Panel>().anchor.lock().unwrap();
            windows_panel::place(&window, anchor, height);
            if window.show().is_ok() {
                let _ = window.set_focus();
                notify_panel_visibility(&window, window.is_visible().unwrap_or(true));
            }
        }
    });
}

const PANEL: &str = "panel";
#[cfg(windows)]
const TRAY: &str = "reelsignal";

#[cfg(not(target_os = "macos"))]
#[derive(Default)]
struct Panel {
    blurred: std::sync::Mutex<Option<Instant>>,
    #[cfg(target_os = "linux")]
    focused: std::sync::atomic::AtomicBool,
    anchor: std::sync::Mutex<Option<PhysicalPosition<f64>>>,
}

#[cfg(not(target_os = "macos"))]
fn dismiss_blurred(window: &tauri::WebviewWindow) {
    *window.state::<Panel>().blurred.lock().unwrap() = Some(Instant::now());
    cancel_open(window);
    let _ = window.hide();
}

#[tauri::command]
fn snapshot(engine: tauri::State<'_, Handle>, fixture: tauri::State<'_, Fixture>) -> Snapshot {
    let mut snapshot = engine.snapshot();
    if fixture.idle {
        snapshot.playback = None;
        snapshot.active_sources.clear();
        snapshot.message = "Nothing playing".into();
    }
    snapshot
}

struct Fixture {
    idle: bool,
}

#[tauri::command]
fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command]
async fn perform(
    app: AppHandle,
    engine: tauri::State<'_, Handle>,
    action: Action,
) -> Result<Option<String>, String> {
    let sign_in = match &action {
        Action::Trakt { .. } => Some(("Trakt", Action::CancelTrakt)),
        Action::PlexPin { .. } => Some(("Plex", Action::CancelPlexPin)),
        _ => None,
    };
    let device_page = matches!(&action, Action::TraktDevicePage);
    let result = engine.action(action).await?;
    if device_page && let Some(url) = result.as_ref() {
        app.opener().open_url(url, None::<&str>).map_err(|_| {
            "Could not open the Trakt activation page. Scan the QR code instead.".to_owned()
        })?;
        return Ok(None);
    }
    if let (Some((provider, cancel)), Some(url)) = (sign_in, result.as_ref()) {
        if app.opener().open_url(url, None::<&str>).is_err() {
            let _ = engine.action(cancel).await;
            return Err(format!(
                "Could not open the browser for {provider} sign-in."
            ));
        }
        return Ok(None);
    }
    Ok(result)
}

#[tauri::command]
async fn test_discord(engine: tauri::State<'_, Handle>) -> Result<&'static str, String> {
    let snapshot = engine.snapshot();
    if snapshot.demo {
        return Err("Discord is unavailable in the preview.".into());
    }
    let id = match snapshot.playback.map(|item| item.content) {
        Some(reelsignal_core::Content::Episode { .. }) => snapshot.settings.series_id,
        _ => snapshot.settings.movie_id,
    };
    // The probe opens its own short-lived handshake. It never sets or clears activity.
    reelsignal_core::discord::Discord::default()
        .verify(&id)
        .await
        .map_err(|error| error.to_string())?;
    Ok("Discord desktop replied.")
}

#[tauri::command]
fn active_link(app: AppHandle, engine: tauri::State<'_, Handle>) -> Result<(), String> {
    if let Some(item) = engine.snapshot().playback {
        app.opener()
            .open_url(item.link.as_str(), None::<&str>)
            .map_err(|_| format!("Could not open {}.", item.source.name()))?;
    }
    Ok(())
}

#[tauri::command]
async fn autostart(
    app: AppHandle,
    engine: tauri::State<'_, Handle>,
    enabled: Option<bool>,
) -> Result<bool, String> {
    if engine.snapshot().demo {
        return Ok(false);
    }
    // The OS registration check can involve disk access and launchctl.
    // Keep the tray responsive while Settings waits for the actual state.
    tauri::async_runtime::spawn_blocking(move || login_registration(&app, enabled))
        .await
        .map_err(|_| "Could not update Launch at Login.".to_owned())?
}

fn login_registration(app: &AppHandle, enabled: Option<bool>) -> Result<bool, String> {
    let login = app.autolaunch();
    let error = |_| "Could not update Launch at Login.".to_owned();
    match enabled {
        Some(true) => login.enable().map_err(error)?,
        Some(false) => login.disable().map_err(error)?,
        None => {}
    }
    let registered = login.is_enabled().map_err(error)?;
    #[cfg(target_os = "macos")]
    if registered {
        return launch_agent_enabled(&app.package_info().name);
    }
    Ok(registered)
}

#[cfg(target_os = "macos")]
fn launch_agent_enabled(label: &str) -> Result<bool, String> {
    use std::process::Command;
    let unavailable = || "Could not read the macOS Launch at Login registration.".to_owned();
    // SAFETY: geteuid has no preconditions and returns the same UID as id -u.
    let uid = unsafe { libc::geteuid() };
    let out = Command::new("/bin/launchctl")
        .args(["print-disabled", &format!("gui/{uid}")])
        .output()
        .map_err(|_| unavailable())?;
    if !out.status.success() {
        return Err(unavailable());
    }
    let list = std::str::from_utf8(&out.stdout).map_err(|_| unavailable())?;
    Ok(!launch_agent_disabled(list, label))
}

#[cfg(any(target_os = "macos", test))]
fn launch_agent_disabled(list: &str, label: &str) -> bool {
    list.lines()
        .filter_map(|line| line.trim().split_once("=>"))
        .any(|(key, value)| {
            key.trim().trim_matches('"') == label
                && matches!(value.trim().trim_end_matches(','), "disabled" | "true")
        })
}

#[cfg(test)]
#[test]
fn launch_agent_status_matches_the_exact_label_and_disabled_override() {
    let list = "disabled services = {\n \"ReelSignal Nuvio Test\" => disabled\n \"ReelSignal\" => enabled\n}";
    assert!(launch_agent_disabled(list, "ReelSignal Nuvio Test"));
    assert!(!launch_agent_disabled(list, "ReelSignal"));
    assert!(!launch_agent_disabled(list, "ReelSignal Nuvio"));
}

#[tauri::command]
fn open_log_directory(app: AppHandle, engine: tauri::State<'_, Handle>) -> Result<(), String> {
    if engine.snapshot().demo {
        return Err("Logs are unavailable in the preview.".into());
    }
    let store = reelsignal_core::storage::Store::standard().map_err(|error| error.to_string())?;
    let directory = store.log_directory().map_err(|error| error.to_string())?;
    app.opener()
        .open_path(directory.to_string_lossy(), None::<&str>)
        .map_err(|_| "Could not open the ReelSignal log folder.".into())
}

#[tauri::command]
fn open_presence_link(
    app: AppHandle,
    engine: tauri::State<'_, Handle>,
    index: usize,
) -> Result<(), String> {
    let snapshot = engine.snapshot();
    let url = snapshot
        .discord_preview
        .as_ref()
        .and_then(|activity| activity.button_url(index))
        .and_then(|url| url::Url::parse(url).ok())
        .filter(|url| url.scheme() == "https")
        .ok_or("This Discord button is no longer available.")?;
    app.opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|_| "Could not open the activity link.".into())
}

#[tauri::command]
fn hide_panel(app: AppHandle) {
    #[cfg(target_os = "macos")]
    macos::hide(&app);
    #[cfg(not(target_os = "macos"))]
    if let Some(window) = app.get_webview_window(PANEL) {
        cancel_open(&window);
        let _ = window.hide();
    }
}

#[tauri::command]
fn resize_panel(app: AppHandle, height: u32) {
    let height = height.clamp(125, 560);
    #[cfg(target_os = "macos")]
    macos::resize(&app, height);
    #[cfg(target_os = "linux")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            use gtk::prelude::WidgetExt;
            let panel = handle.state::<Panel>();
            if let Some(window) = handle.get_webview_window(PANEL)
                && let Ok(gtk) = window.gtk_window()
                && gtk.is_visible()
            {
                let anchor = *panel.anchor.lock().unwrap();
                linux::panel::place(&gtk, linux_point(anchor), height as i32);
            }
        });
    }
    #[cfg(windows)]
    if let Some(window) = app.get_webview_window(PANEL) {
        let anchor = *window.state::<Panel>().anchor.lock().unwrap();
        windows_panel::place(&window, anchor, height);
    }
}

#[tauri::command]
async fn quit(app: AppHandle) {
    let _ = app.state::<Handle>().action(Action::Quit).await;
    app.exit(0);
}

#[cfg(windows)]
fn show(app: &AppHandle, anchor: Option<PhysicalPosition<f64>>, toggle: bool) {
    let Some(window) = app.get_webview_window(PANEL) else {
        return;
    };
    let panel = app.state::<Panel>();
    if window.is_visible().unwrap_or(false) {
        if toggle {
            cancel_open(&window);
            let _ = window.hide();
        }
        return;
    }
    if toggle
        && panel
            .blurred
            .lock()
            .unwrap()
            .is_some_and(|last| last.elapsed() < Duration::from_millis(160))
    {
        return;
    }
    *panel.anchor.lock().unwrap() = anchor;
    prepare_panel(&window, toggle);
}

#[cfg(target_os = "linux")]
fn linux_point(anchor: Option<PhysicalPosition<f64>>) -> Option<(i32, i32)> {
    anchor.map(|point| (point.x as i32, point.y as i32))
}

#[cfg(target_os = "linux")]
fn show(app: &AppHandle, anchor: Option<PhysicalPosition<f64>>, toggle: bool) {
    use gtk::prelude::*;
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(PANEL) else {
            return;
        };
        let Ok(gtk) = window.gtk_window() else { return };
        let panel = handle.state::<Panel>();
        if gtk.is_visible() {
            if toggle {
                panel
                    .focused
                    .store(false, std::sync::atomic::Ordering::Relaxed);
                cancel_open(&window);
                gtk.hide();
            }
            return;
        }
        if toggle
            && panel
                .blurred
                .lock()
                .unwrap()
                .is_some_and(|last| last.elapsed() < Duration::from_millis(160))
        {
            return;
        }
        let mut previous = panel.anchor.lock().unwrap();
        *previous = if toggle { anchor } else { anchor.or(*previous) };
        drop(previous);
        prepare_panel(&window, toggle);
    });
}

#[cfg(windows)]
fn tray(app: &AppHandle, demo: bool) -> tauri::Result<()> {
    let tray = TrayIconBuilder::with_id(TRAY).tooltip(if demo {
        "ReelSignal (fixture)"
    } else {
        "ReelSignal"
    });
    let tray = tray.icon(tray_image(false));
    tray.on_tray_icon_event(|tray, event| {
        if let TrayIconEvent::Click {
            position,
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            show(tray.app_handle(), Some(position), true);
        }
    })
    .build(app)?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn tray_image(update: bool) -> Image<'static> {
    const TV: [&str; 13] = [
        "..................",
        ".################.",
        "##################",
        "#######-##########",
        "#######---########",
        "#######-----######",
        "#######---########",
        "#######-##########",
        "##################",
        ".################.",
        "..................",
        ".....########.....",
        "..................",
    ];
    const DOWNLOAD: [&str; 13] = [
        "......######......",
        "....##......##....",
        "...#..........#...",
        "..#.....##.....#..",
        ".#......##......#.",
        ".#...#..##..#...#.",
        ".#....######....#.",
        ".#.....####.....#.",
        ".#......##......#.",
        "..#............#..",
        "...#..........#...",
        "....##......##....",
        "......######......",
    ];
    let mark = if update { DOWNLOAD } else { TV };
    let mut rgba = Vec::with_capacity(36 * 36 * 4);
    for y in 0..36 {
        for x in 0..36 {
            let row = (y / 2_i32) - 3;
            let fill = (0..13).contains(&row) && mark[row as usize].as_bytes()[x / 2] == b'#';
            rgba.extend_from_slice(&[230, 230, 230, if fill { 255 } else { 0 }]);
        }
    }
    Image::new_owned(rgba, 36, 36)
}

fn update_badge(app: &AppHandle, available: bool) {
    #[cfg(target_os = "macos")]
    macos::badge(
        app,
        available,
        locale::text(
            &app.state::<Handle>().snapshot(),
            "ReelSignal update available",
        ),
    );
    #[cfg(target_os = "linux")]
    linux::badge(app, available);
    #[cfg(windows)]
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_icon(Some(tray_image(available)));
        let key = if available {
            "ReelSignal update available"
        } else {
            "ReelSignal"
        };
        let _ = tray.set_tooltip(Some(locale::text(&app.state::<Handle>().snapshot(), key)));
    }
}

fn open_panel(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    macos::show(app);
    #[cfg(not(target_os = "macos"))]
    show(app, None, false);
}

fn callback(app: AppHandle, url: Url) {
    let state = app.state::<Handle>().snapshot();
    if state.demo || !state.signing_in || state.trakt_device.is_some() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        let _ = app.state::<Handle>().callback(url).await;
        open_panel(&app);
    });
}

fn configure_demo(config: &mut tauri::Config, requested: bool) -> bool {
    let fixture_bundle = cfg!(all(debug_assertions, target_os = "macos"))
        && config.identifier == "org.valhalladev.ReelSignal.RustFixture";
    // The single-instance plugin forwards arguments to the running instance
    // with this identifier before setup. Keep preview and normal launches apart.
    if requested && !fixture_bundle {
        config.identifier.push_str(".Demo");
    }
    requested || fixture_bundle
}

#[cfg(test)]
#[test]
fn demo_is_separate_from_the_normal_instance_and_cannot_manage_connections() {
    let mut config = tauri::Config {
        identifier: "org.example.test".into(),
        ..Default::default()
    };
    assert!(!configure_demo(&mut config, false));
    assert_eq!(config.identifier, "org.example.test");
    let demo = configure_demo(&mut config, true);
    assert!(demo);
    assert_eq!(config.identifier, "org.example.test.Demo");
    let (_, handle) = Engine::new(demo, "en-US".into(), String::new());
    assert!(require_live_connections(&handle).is_err());
    let (_, handle) = Engine::new(false, "en-US".into(), String::new());
    assert!(require_live_connections(&handle).is_ok());
}

fn main() {
    let mut context = tauri::generate_context!();
    #[cfg(feature = "movier-local")]
    {
        // Keep the local gateway candidate out of the installed application's
        // single-instance channel, data directories and deep link handling.
        let config = context.config_mut();
        config.identifier.push_str(".MovierPreview");
        config.plugins.0.remove("deep-link");
    }
    let idle = std::env::args().any(|value| value == "--demo-idle");
    let demo = configure_demo(
        context.config_mut(),
        cfg!(feature = "movier-local") || idle || std::env::args().any(|value| value == "--demo"),
    );
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _| {
            #[cfg(windows)]
            if argv.iter().skip(1).any(|arg| arg == "--quit-for-update") {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if app.try_state::<Handle>().is_some() {
                        quit(app).await;
                    } else {
                        app.exit(0);
                    }
                });
                return;
            }
            if !argv.iter().any(|arg| arg.starts_with("reelsignal:")) {
                open_panel(app);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            snapshot,
            discover_media_servers,
            app_version,
            perform,
            active_link,
            test_discord,
            autostart,
            open_log_directory,
            open_presence_link,
            hide_panel,
            native_glass_available,
            panel_ready,
            present_panel,
            resize_panel,
            quit,
            nuvio::lan::nuvio_network,
            nuvio::nuvio_status,
            nuvio::start_nuvio,
            nuvio::stop_nuvio,
            updates::status,
            updates::check,
            updates::install,
        ])
        .setup(move |app| {
            #[cfg(windows)]
            if std::env::args()
                .skip(1)
                .any(|arg| arg == "--quit-for-update")
            {
                // If no primary instance exists, the installer needs no new tray app.
                std::process::exit(0);
            }
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let language = sys_locale::get_locale().unwrap_or_else(|| "en-US".into());
            #[cfg(feature = "movier")]
            let key = String::new();
            #[cfg(not(feature = "movier"))]
            let key = option_env!("REELSIGNAL_TMDB_KEY")
                .unwrap_or_default()
                .trim()
                .to_owned();
            let (engine, handle) = Engine::new(demo, language, key);
            app.manage(handle);
            app.manage(Fixture { idle });
            app.manage(std::sync::Mutex::new(Presentation::default()));
            #[cfg(not(target_os = "macos"))]
            app.manage(Panel::default());
            app.manage(updates::Updates::default());
            app.manage(nuvio::Receiver::default());
            tauri::async_runtime::spawn(engine.run());
            if !demo {
                tauri::async_runtime::spawn(nuvio::restore(app.handle().clone()));
            }

            let window =
                WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("index.html".into()))
                    .title(if demo {
                        "ReelSignal Fixture"
                    } else {
                        "ReelSignal"
                    })
                    .visible(false)
                    .decorations(false)
                    .transparent(true)
                    .shadow(false)
                    .resizable(cfg!(target_os = "linux"))
                    .skip_taskbar(true)
                    .always_on_top(true)
                    .inner_size(360.0, 265.0)
                    .on_navigation(|url| {
                        matches!(url.scheme(), "tauri" | "http" | "https")
                            && matches!(url.host_str(), Some("localhost" | "tauri.localhost"))
                    })
                    .build()?;
            #[cfg(target_os = "linux")]
            linux::panel::configure(&window.gtk_window()?);
            #[cfg(target_os = "macos")]
            macos::install(&window, demo)?;
            #[cfg(not(target_os = "macos"))]
            {
                let events = window.clone();
                window.on_window_event(move |event| match event {
                    WindowEvent::Focused(focused) => {
                        #[cfg(target_os = "linux")]
                        let panel = events.state::<Panel>();
                        #[cfg(target_os = "linux")]
                        // A remapped GTK window can emit focus loss before receiving focus.
                        let dismiss = panel
                            .focused
                            .swap(*focused, std::sync::atomic::Ordering::Relaxed)
                            && !*focused;
                        #[cfg(windows)]
                        let dismiss = !*focused && !demo;
                        if dismiss && events.is_visible().unwrap_or(false) {
                            #[cfg(target_os = "linux")]
                            if !linux::panel::uses_layer_shell() {
                                let events = events.clone();
                                // X11 can briefly drop focus while applying a new mapped geometry.
                                gtk::glib::timeout_add_local_once(
                                    Duration::from_millis(40),
                                    move || {
                                        if !events
                                            .state::<Panel>()
                                            .focused
                                            .load(std::sync::atomic::Ordering::Relaxed)
                                            && events.is_visible().unwrap_or(false)
                                        {
                                            dismiss_blurred(&events);
                                        }
                                    },
                                );
                                return;
                            }
                            dismiss_blurred(&events);
                        }
                    }
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        cancel_open(&events);
                        let _ = events.hide();
                    }
                    _ => {}
                });
                #[cfg(windows)]
                tray(app.handle(), demo)?;
                #[cfg(target_os = "linux")]
                if let Err(error) = linux::install(app.handle(), demo) {
                    eprintln!("ReelSignal could not start its system tray icon: {error}");
                }
            }
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                for url in event.urls() {
                    callback(handle.clone(), url);
                }
            });
            #[cfg(any(windows, target_os = "linux"))]
            if !demo && let Ok(Some(urls)) = app.deep_link().get_current() {
                for url in urls {
                    callback(app.handle().clone(), url);
                }
            }
            let demo_auto_open = demo
                && !cfg!(target_os = "macos")
                && !(cfg!(target_os = "linux") && std::env::args().any(|arg| arg == "--tray-only"));
            if demo_auto_open || std::env::args().any(|arg| arg == "--show") {
                open_panel(app.handle());
            }
            if !demo {
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    loop {
                        updates::refresh(&app).await;
                        tokio::time::sleep(Duration::from_secs(24 * 60 * 60)).await;
                    }
                });
            }
            Ok(())
        })
        .build(context)
        .expect("initialize ReelSignal desktop")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } = event
            {
                api.prevent_exit();
                let handle = app.clone();
                tauri::async_runtime::spawn(async move { quit(handle).await });
            }
        });
}
