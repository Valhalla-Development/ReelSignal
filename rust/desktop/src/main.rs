#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(target_os = "macos")]
mod macos;
mod updates;

use reelsignal_core::engine::{Action, Engine, Handle, Snapshot};
use std::time::Duration;
#[cfg(not(target_os = "macos"))]
use std::time::Instant;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
#[cfg(not(target_os = "macos"))]
use tauri::{
    LogicalSize, PhysicalPosition, WebviewWindow, WindowEvent,
    image::Image,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_opener::OpenerExt;
use url::Url;

const PANEL: &str = "panel";
#[cfg(not(target_os = "macos"))]
const TRAY: &str = "reelsignal";

#[cfg(not(target_os = "macos"))]
#[derive(Default)]
struct Panel {
    blurred: std::sync::Mutex<Option<Instant>>,
    anchor: std::sync::Mutex<Option<PhysicalPosition<f64>>>,
}

#[tauri::command]
fn snapshot(engine: tauri::State<'_, Handle>, fixture: tauri::State<'_, Fixture>) -> Snapshot {
    let mut snapshot = engine.snapshot();
    if fixture.idle {
        snapshot.playback = None;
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
    let sign_in = matches!(action, Action::Trakt { .. });
    let result = engine.action(action).await?;
    if sign_in && let Some(url) = result {
        if app.opener().open_url(url, None::<&str>).is_err() {
            let _ = engine.action(Action::CancelTrakt).await;
            return Err("Could not open the browser for Trakt sign-in.".into());
        }
        return Ok(None);
    }
    Ok(result)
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
fn autostart(
    app: AppHandle,
    engine: tauri::State<'_, Handle>,
    enabled: Option<bool>,
) -> Result<bool, String> {
    if engine.snapshot().demo {
        return Ok(false);
    }
    let login = app.autolaunch();
    let error = |_| "Could not update Launch at Login.".to_owned();
    match enabled {
        Some(true) => login.enable().map_err(error)?,
        Some(false) => login.disable().map_err(error)?,
        None => {}
    }
    login.is_enabled().map_err(error)
}

#[tauri::command]
fn hide_panel(app: AppHandle) {
    #[cfg(target_os = "macos")]
    macos::hide(&app);
    #[cfg(not(target_os = "macos"))]
    if let Some(window) = app.get_webview_window(PANEL) {
        let _ = window.hide();
    }
}

#[tauri::command]
fn resize_panel(app: AppHandle, height: u32) {
    let height = height.clamp(125, 560);
    #[cfg(target_os = "macos")]
    macos::resize(&app, height);
    #[cfg(not(target_os = "macos"))]
    if let Some(window) = app.get_webview_window(PANEL) {
        let _ = window.set_size(LogicalSize::new(360, height));
        let panel = app.state::<Panel>();
        if let Some(anchor) = *panel.anchor.lock().unwrap() {
            position(&window, anchor);
        }
    }
}

#[tauri::command]
async fn quit(app: AppHandle) {
    let _ = app.state::<Handle>().action(Action::Quit).await;
    app.exit(0);
}

#[cfg(not(target_os = "macos"))]
fn position(window: &WebviewWindow, point: PhysicalPosition<f64>) {
    let Ok(Some(monitor)) = window.monitor_from_point(point.x, point.y) else {
        return;
    };
    let Ok(size) = window.outer_size() else {
        return;
    };
    let work = monitor.work_area();
    let margin = 4;
    let left = work.position.x + margin;
    let top = work.position.y + margin;
    let right = (work.position.x + work.size.width as i32 - size.width as i32 - margin).max(left);
    let bottom = (work.position.y + work.size.height as i32 - size.height as i32 - margin).max(top);
    let x = (point.x.round() as i32 - size.width as i32 / 2).clamp(left, right);
    let y = (point.y.round() as i32 - size.height as i32 - 16).clamp(top, bottom);
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

#[cfg(not(target_os = "macos"))]
fn show(app: &AppHandle, anchor: Option<PhysicalPosition<f64>>, toggle: bool) {
    let Some(window) = app.get_webview_window(PANEL) else {
        return;
    };
    let panel = app.state::<Panel>();
    if toggle && window.is_visible().unwrap_or(false) {
        let _ = window.hide();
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
    match anchor {
        Some(anchor) => position(&window, anchor),
        None => {
            let _ = window.center();
        }
    }
    let _ = window.show();
    let _ = window.set_focus();
}

#[cfg(not(target_os = "macos"))]
fn tray(app: &AppHandle, demo: bool) -> tauri::Result<()> {
    let tray = TrayIconBuilder::with_id(TRAY).tooltip(if demo {
        "ReelSignal (fixture)"
    } else {
        "ReelSignal"
    });
    let tray = tray.icon(tray_image(false));
    #[cfg(target_os = "linux")]
    let tray = {
        use tauri::menu::{Menu, MenuItem};
        let open = MenuItem::with_id(app, "open", "Open ReelSignal", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quit ReelSignal", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &quit])?;
        tray.menu(&menu)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "open" => show(app, None, true),
                "quit" => {
                    tauri::async_runtime::spawn(quit_app(app.clone()));
                }
                _ => {}
            })
    };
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

#[cfg(target_os = "linux")]
async fn quit_app(app: AppHandle) {
    quit(app).await;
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
    macos::badge(app, available);
    #[cfg(not(target_os = "macos"))]
    if let Some(tray) = app.tray_by_id(TRAY) {
        let _ = tray.set_icon(Some(tray_image(available)));
        let _ = tray.set_tooltip(Some(if available {
            "ReelSignal update available"
        } else {
            "ReelSignal"
        }));
    }
}

fn open_panel(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    macos::show(app);
    #[cfg(not(target_os = "macos"))]
    show(app, None, false);
}

fn callback(app: AppHandle, url: Url) {
    tauri::async_runtime::spawn(async move {
        let _ = app.state::<Handle>().callback(url).await;
        if !app.state::<Handle>().snapshot().demo {
            open_panel(&app);
        }
    });
}

fn main() {
    let context = tauri::generate_context!();
    let fixture_bundle = cfg!(all(debug_assertions, target_os = "macos"))
        && context.config().identifier == "org.valhalladev.ReelSignal.RustFixture";
    let idle = std::env::args().any(|value| value == "--demo-idle");
    let demo = fixture_bundle || idle || std::env::args().any(|value| value == "--demo");
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _| {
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
            app_version,
            perform,
            active_link,
            autostart,
            hide_panel,
            resize_panel,
            quit,
            updates::status,
            updates::check,
            updates::install,
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let language = sys_locale::get_locale().unwrap_or_else(|| "en-US".into());
            let key = option_env!("REELSIGNAL_TMDB_KEY")
                .unwrap_or_default()
                .trim()
                .to_owned();
            let (engine, handle) = Engine::new(demo, language, key);
            app.manage(handle);
            app.manage(Fixture { idle });
            #[cfg(not(target_os = "macos"))]
            app.manage(Panel::default());
            app.manage(updates::Updates::default());
            tauri::async_runtime::spawn(engine.run());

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
                    .resizable(false)
                    .skip_taskbar(true)
                    .always_on_top(true)
                    .inner_size(360.0, 265.0)
                    .on_navigation(|url| {
                        matches!(url.scheme(), "tauri" | "http" | "https")
                            && matches!(url.host_str(), Some("localhost" | "tauri.localhost"))
                    })
                    .build()?;
            #[cfg(target_os = "macos")]
            macos::install(&window, demo)?;
            #[cfg(not(target_os = "macos"))]
            {
                let events = window.clone();
                window.on_window_event(move |event| match event {
                    WindowEvent::Focused(false)
                        if !demo && events.is_visible().unwrap_or(false) =>
                    {
                        *events.state::<Panel>().blurred.lock().unwrap() = Some(Instant::now());
                        let _ = events.hide();
                    }
                    WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = events.hide();
                    }
                    _ => {}
                });
                tray(app.handle(), demo)?;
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
            if (demo && !cfg!(target_os = "macos")) || std::env::args().any(|arg| arg == "--show") {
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
