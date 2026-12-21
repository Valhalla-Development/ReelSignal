use gtk::gdk::{self, Rectangle};
use gtk::glib::translate::ToGlibPtr;
use gtk::prelude::*;
use std::sync::OnceLock;

pub const WIDTH: i32 = 360;
const GAP: i32 = 4;
const FALLBACK_PANEL_HEIGHT: i32 = 32;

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
            (layer.zone)(window, -1); // Margins are relative to the full output.
            (layer.keyboard)(window, 2); // GTK_LAYER_SHELL_KEYBOARD_MODE_ON_DEMAND
        }
    }
}

pub fn place(window: &gtk::ApplicationWindow, point: Option<(i32, i32)>, height: i32) {
    window.resize(WIDTH, height);
    let display = WidgetExt::display(window);
    let monitor = point
        .and_then(|(x, y)| display.monitor_at_point(x, y))
        .or_else(|| display.primary_monitor())
        .or_else(|| display.monitor(0));
    let Some(monitor) = monitor else { return };
    let bounds = monitor.geometry();
    let layer = LAYER_SHELL.get().and_then(Option::as_ref);
    let area = if layer.is_some() {
        bounds
    } else {
        monitor.workarea()
    };
    let (x, y, bottom) = placement(bounds, area, point, height);
    if let Some(layer) = layer {
        let window = window.upcast_ref::<gtk::Window>().to_glib_none().0;
        unsafe {
            (layer.monitor)(window, monitor.to_glib_none().0);
            for (edge, anchored, margin) in [
                (Edge::Left, true, x - bounds.x()),
                (Edge::Right, false, 0),
                (Edge::Top, !bottom, y - bounds.y()),
                (
                    Edge::Bottom,
                    bottom,
                    bounds.y() + bounds.height() - y - height,
                ),
            ] {
                (layer.anchor)(window, edge, i32::from(anchored));
                (layer.margin)(window, edge, margin.max(0));
            }
        }
    } else if point.is_some() {
        window.move_(x, y);
    } else {
        window.set_position(gtk::WindowPosition::Center);
    }
}

fn placement(
    bounds: Rectangle,
    area: Rectangle,
    point: Option<(i32, i32)>,
    height: i32,
) -> (i32, i32, bool) {
    let left = area.x() + GAP;
    let right = (area.x() + area.width() - WIDTH - GAP).max(left);
    let top = area.y() + GAP;
    let bottom = (area.y() + area.height() - height - GAP).max(top);
    let Some((x, y)) = point else {
        return (
            right.min((bounds.x() + bounds.width() - WIDTH - 240).max(left)),
            (bounds.y() + FALLBACK_PANEL_HEIGHT).clamp(top, bottom),
            false,
        );
    };
    let above = y > bounds.y() + bounds.height() / 2;
    // Hosts can supply a pointer position inside the item or the item's edge.
    // Leave room for the rest of the tray before clamping to the available area.
    let y = if above {
        y - GAP - 12 - height
    } else {
        y + GAP + 12
    };
    (
        (x - WIDTH / 2).clamp(left, right),
        y.clamp(top, bottom),
        above,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_to_tray_edge_on_scaled_or_secondary_output() {
        let monitor = Rectangle::new(-1200, 40, 1200, 800);
        assert_eq!(
            placement(monitor, monitor, Some((-520, 57)), 180),
            (-700, 73, false)
        );
        assert_eq!(
            placement(monitor, monitor, Some((-100, 820)), 180),
            (-364, 624, true)
        );
    }

    #[test]
    fn respects_x11_work_area_and_uses_top_right_without_coordinates() {
        let monitor = Rectangle::new(0, 0, 1600, 900);
        let work = Rectangle::new(0, 40, 1600, 860);
        assert_eq!(
            placement(monitor, work, Some((1560, 15)), 260),
            (1236, 44, false)
        );
        assert_eq!(placement(monitor, monitor, None, 260), (1000, 32, false));
    }
}
