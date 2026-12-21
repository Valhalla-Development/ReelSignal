use gtk::gdk::{self, Rectangle};
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use std::sync::OnceLock;

pub const WIDTH: i32 = 360;
const GAP: i32 = 4;
const FALLBACK_PANEL_HEIGHT: i32 = 32;
const PANEL_HALF_HEIGHT: i32 = 12;

#[repr(i32)]
#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

type Window = *mut gtk::ffi::GtkWindow;
type Monitor = *mut gdk::ffi::GdkMonitor;

struct LayerShell {
    _library: libloading::Library,
    init: unsafe extern "C" fn(Window),
    monitor: unsafe extern "C" fn(Window, Monitor),
    layer: unsafe extern "C" fn(Window, i32),
    anchor: unsafe extern "C" fn(Window, Edge, i32),
    margin: unsafe extern "C" fn(Window, Edge, i32),
    zone: unsafe extern "C" fn(Window, i32),
    keyboard: unsafe extern "C" fn(Window, i32),
}

static LAYER_SHELL: OnceLock<Option<LayerShell>> = OnceLock::new();

impl LayerShell {
    fn load() -> Option<Self> {
        // Load GTK layer-shell only on desktops that provide it. The library must
        // outlive all GTK windows configured through these function pointers.
        unsafe {
            let library = libloading::Library::new("libgtk-layer-shell.so.0").ok()?;
            let supported = library
                .get::<unsafe extern "C" fn() -> i32>(b"gtk_layer_is_supported")
                .ok()?;
            let protocol = library
                .get::<unsafe extern "C" fn() -> u32>(b"gtk_layer_get_protocol_version")
                .ok()?;
            if supported() == 0 || protocol() < 4 {
                return None;
            }
            Some(Self {
                init: *library.get(b"gtk_layer_init_for_window").ok()?,
                monitor: *library.get(b"gtk_layer_set_monitor").ok()?,
                layer: *library.get(b"gtk_layer_set_layer").ok()?,
                anchor: *library.get(b"gtk_layer_set_anchor").ok()?,
                margin: *library.get(b"gtk_layer_set_margin").ok()?,
                zone: *library.get(b"gtk_layer_set_exclusive_zone").ok()?,
                keyboard: *library.get(b"gtk_layer_set_keyboard_mode").ok()?,
                _library: library,
            })
        }
    }
}

pub fn configure(window: &gtk::ApplicationWindow) {
    if let Some(layer) = LAYER_SHELL.get_or_init(LayerShell::load) {
        let window = window.upcast_ref::<gtk::Window>().to_glib_none().0;
        unsafe {
            (layer.init)(window);
            (layer.layer)(window, 3); // GTK_LAYER_SHELL_LAYER_OVERLAY
            (layer.zone)(window, 0); // Respect desktop panels without reserving any screen space.
            (layer.keyboard)(window, 2); // GTK_LAYER_SHELL_KEYBOARD_MODE_ON_DEMAND
        }
    }
}

pub fn uses_layer_shell() -> bool {
    LAYER_SHELL.get().is_some_and(Option::is_some)
}

pub fn present(window: &gtk::ApplicationWindow, point: Option<(i32, i32)>, height: i32) {
    place(window, point, height);
    window.show_all();
    window.present();
    if !uses_layer_shell() && point.is_some() {
        let window = window.clone();
        gtk::glib::idle_add_local_once(move || {
            if window.is_visible() {
                // GTK can restore the last X11 position on map. Apply the anchor after mapping.
                place(&window, point, height);
            }
        });
    }
}

pub fn place(window: &gtk::ApplicationWindow, point: Option<(i32, i32)>, height: i32) {
    let display = WidgetExt::display(window);
    let point = logical_point(point, plasma_scale());
    let monitor = point
        .and_then(|(x, y)| display.monitor_at_point(x, y))
        .or_else(|| display.primary_monitor())
        .or_else(|| display.monitor(0));
    let Some(monitor) = monitor else {
        window.resize(WIDTH, height);
        return;
    };
    let bounds = monitor.geometry();
    let area = monitor.workarea();
    let placement = placement(bounds, area, point, height);
    window.resize(placement.width, placement.height);
    if let Some(layer) = LAYER_SHELL.get().and_then(Option::as_ref) {
        // Layer surfaces use the GTK toplevel's size request for subsequent configures.
        window.set_size_request(placement.width, placement.height);
        let surface = window.upcast_ref::<gtk::Window>().to_glib_none().0;
        unsafe {
            (layer.monitor)(surface, monitor.to_glib_none().0);
            for (edge, anchored, margin) in [
                (Edge::Left, true, placement.x - area.x()),
                (Edge::Right, false, 0),
                (
                    Edge::Top,
                    !placement.above,
                    if point.is_none() && area == bounds {
                        FALLBACK_PANEL_HEIGHT
                    } else {
                        GAP
                    },
                ),
                (Edge::Bottom, placement.above, GAP),
            ] {
                (layer.anchor)(surface, edge, i32::from(anchored));
                (layer.margin)(surface, edge, margin.max(0));
            }
        }
    } else if point.is_some() {
        window.move_(placement.x, placement.y);
    } else {
        window.set_position(gtk::WindowPosition::Center);
    }
}

fn plasma_scale() -> f64 {
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktop| {
        desktop
            .split(':')
            .any(|name| name.eq_ignore_ascii_case("KDE"))
    });
    if !kde || LAYER_SHELL.get().is_none_or(Option::is_none) {
        return 1.0;
    }

    // Plasma sends XWayland coordinates to StatusNotifier clients, even native Wayland clients.
    // Read only the scale entry. KConfig group and key annotations can prevent GLib from
    // parsing the rest of this file as a standard key file.
    std::fs::read_to_string(gtk::glib::user_config_dir().join("kwinrc"))
        .ok()
        .as_deref()
        .and_then(xwayland_scale)
        .unwrap_or(1.0)
}

fn xwayland_scale(config: &str) -> Option<f64> {
    config
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Xwayland]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key.trim() != "Scale" {
                return None;
            }
            value
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|scale| scale.is_finite() && *scale > 0.0)
        })
}

fn logical_point(point: Option<(i32, i32)>, scale: f64) -> Option<(i32, i32)> {
    point.map(|(x, y)| {
        (
            (f64::from(x) / scale).round() as i32,
            (f64::from(y) / scale).round() as i32,
        )
    })
}

#[derive(Debug, PartialEq)]
struct Placement {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    above: bool,
}

fn placement(
    bounds: Rectangle,
    area: Rectangle,
    point: Option<(i32, i32)>,
    height: i32,
) -> Placement {
    let left = area.x() + GAP;
    let width = WIDTH.min((area.width() - 2 * GAP).max(1));
    let right = (area.x() + area.width() - width - GAP).max(left);
    let top = area.y() + GAP;
    let bottom = (area.y() + area.height() - GAP).max(top + 1);
    let (x, tray_y) =
        point.unwrap_or((right + width / 2 - 240, bounds.y() + FALLBACK_PANEL_HEIGHT));
    let above = tray_y > bounds.y() + bounds.height() / 2;
    // GDK can report the whole output on Wayland. The click gives an upper bound on
    // the available height while the compositor supplies the actual panel boundary.
    let edge = if above {
        (tray_y - PANEL_HALF_HEIGHT - GAP).clamp(top + 1, bottom)
    } else {
        (tray_y + PANEL_HALF_HEIGHT + GAP).clamp(top, bottom - 1)
    };
    let room = if above { edge - top } else { bottom - edge };
    let height = height.min(room);
    Placement {
        x: (x - width / 2).clamp(left, right),
        y: if above { edge - height } else { edge },
        width,
        height,
        above,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_plasma_coordinates_keep_bottom_edge_fixed() {
        let monitor = Rectangle::new(0, 0, 1280, 640);
        let raw = Some((1590, 937));
        let scale =
            xwayland_scale("[Other]\nScale=2\n[Xwayland]\nScale=1.5\n[Next]\nScale=3").unwrap();
        let click = logical_point(raw, scale);
        assert_eq!(click, Some((1060, 625)));
        let home = placement(monitor, monitor, click, 244);
        let settings = placement(monitor, monitor, click, 472);
        assert!(home.above && settings.above);
        assert_eq!(home.x, 880);
        assert_eq!(home.y + home.height, settings.y + settings.height);
        assert_eq!(settings.y, home.y - (472 - 244));
    }

    #[test]
    fn short_work_area_caps_nested_views_above_the_tray() {
        let monitor = Rectangle::new(-1200, 40, 1200, 400);
        let work = Rectangle::new(-1200, 60, 1200, 335);
        let settings = placement(monitor, work, Some((-100, 418)), 550);
        assert_eq!(
            settings,
            Placement {
                x: -364,
                y: 64,
                width: 360,
                height: 327,
                above: true
            }
        );
    }

    #[test]
    fn top_tray_and_missing_coordinates_stay_inside_work_area() {
        let monitor = Rectangle::new(0, 0, 1600, 900);
        let work = Rectangle::new(0, 40, 1600, 860);
        assert_eq!(
            placement(monitor, work, Some((1560, 15)), 260),
            Placement {
                x: 1236,
                y: 44,
                width: 360,
                height: 260,
                above: false
            }
        );
        assert_eq!(placement(monitor, monitor, None, 260).x, 996);
    }
}
