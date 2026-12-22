use tauri::{LogicalSize, PhysicalPosition, PhysicalSize, Rect};

#[cfg(windows)]
use tauri::{Manager, WebviewWindow, window::Monitor};

#[derive(Clone, Copy)]
struct WorkArea {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

fn notification_icon(rect: Rect) -> Option<PhysicalPosition<f64>> {
    let (tauri::Position::Physical(origin), tauri::Size::Physical(size)) =
        (rect.position, rect.size)
    else {
        return None;
    };
    (size.width > 0 && size.height > 0).then(|| {
        PhysicalPosition::new(
            f64::from(origin.x) + f64::from(size.width) / 2.0,
            f64::from(origin.y) + f64::from(size.height) / 2.0,
        )
    })
}

impl WorkArea {
    fn contains(self, point: PhysicalPosition<f64>) -> bool {
        point.x >= f64::from(self.left)
            && point.x < f64::from(self.right)
            && point.y >= f64::from(self.top)
            && point.y < f64::from(self.bottom)
    }

    fn popup(
        self,
        monitor: WorkArea,
        icon: Option<PhysicalPosition<f64>>,
        size: PhysicalSize<u32>,
    ) -> PhysicalPosition<i32> {
        let margin = 4;
        let width = size.width as i32;
        let height = size.height as i32;
        let left = self.left + margin;
        let top = self.top + margin;
        let right = (self.right - margin - width).max(left);
        let bottom = (self.bottom - margin - height).max(top);
        // The reserved strip identifies the taskbar edge. An auto-hidden taskbar
        // can leave no reservation, in which case the bottom edge is the fallback.
        let strips = [
            self.top - monitor.top,
            self.left - monitor.left,
            monitor.right - self.right,
            monitor.bottom - self.bottom,
        ];
        let edge = strips
            .into_iter()
            .enumerate()
            .max_by_key(|(_, size)| *size)
            .map_or(3, |(edge, _)| edge);
        let center_x = icon.map_or(right, |point| point.x.round() as i32 - width / 2);
        let center_y = icon.map_or(bottom, |point| point.y.round() as i32 - height / 2);
        let (x, y) = match edge {
            0 => (center_x, top),
            1 => (left, center_y),
            2 => (right, center_y),
            _ => (center_x, bottom),
        };
        PhysicalPosition::new(x.clamp(left, right), y.clamp(top, bottom))
    }
}

#[cfg(windows)]
fn areas(monitor: &Monitor) -> (WorkArea, WorkArea) {
    let work = monitor.work_area();
    let origin = monitor.position();
    let size = monitor.size();
    (
        WorkArea {
            left: work.position.x,
            top: work.position.y,
            right: work.position.x + work.size.width as i32,
            bottom: work.position.y + work.size.height as i32,
        },
        WorkArea {
            left: origin.x,
            top: origin.y,
            right: origin.x + size.width as i32,
            bottom: origin.y + size.height as i32,
        },
    )
}

#[cfg(windows)]
fn foreground_point() -> Option<PhysicalPosition<f64>> {
    use windows_sys::Win32::{
        Foundation::RECT,
        Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        },
        UI::WindowsAndMessaging::GetForegroundWindow,
    };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT::default(),
        rcWork: RECT::default(),
        dwFlags: 0,
    };
    // The foreground HWND identifies the browser's monitor before the panel takes focus.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
    }
    let bounds = info.rcMonitor;
    Some(PhysicalPosition::new(
        (f64::from(bounds.left) + f64::from(bounds.right)) / 2.0,
        (f64::from(bounds.top) + f64::from(bounds.bottom)) / 2.0,
    ))
}

#[cfg(windows)]
pub fn place(window: &WebviewWindow, click: Option<PhysicalPosition<f64>>, height: u32) {
    let monitor_at =
        |point: PhysicalPosition<f64>| window.monitor_from_point(point.x, point.y).ok().flatten();
    let tray = click
        .map(|point| (point, false))
        .or_else(|| {
            let rect = window.app_handle().tray_by_id(crate::TRAY)?.rect().ok()??;
            notification_icon(rect).map(|point| (point, true))
        })
        .and_then(|(point, check_strip)| {
            let monitor = monitor_at(point)?;
            let (work, bounds) = areas(&monitor);
            // In overflow, the shell can report a rectangle inside the work area.
            (!check_strip || (bounds.contains(point) && !work.contains(point)))
                .then_some((monitor, Some(point)))
        });
    let target = tray.or_else(|| {
        foreground_point()
            .and_then(monitor_at)
            .or_else(|| window.cursor_position().ok().and_then(monitor_at))
            .or_else(|| window.primary_monitor().ok().flatten())
            .map(|monitor| (monitor, None))
    });
    let Some((monitor, icon)) = target else {
        let _ = window.set_size(LogicalSize::new(360, height));
        return;
    };
    let (work, bounds) = areas(&monitor);
    let size = LogicalSize::new(360, height).to_physical(monitor.scale_factor());
    let _ = window.set_position(work.popup(bounds, icon, size));
    let _ = window.set_size(size);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_return_uses_notification_icon_for_normal_tray() {
        let screen = WorkArea {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let work = WorkArea {
            bottom: 1030,
            ..screen
        };
        let rect = Rect {
            position: PhysicalPosition::new(1510, 1040).into(),
            size: PhysicalSize::new(24, 24).into(),
        };
        let icon = notification_icon(rect).unwrap();
        assert!(!work.contains(icon));
        let size = LogicalSize::new(360, 240).to_physical(1.5);
        assert_eq!(
            work.popup(screen, Some(icon), size),
            PhysicalPosition::new(1252, 666)
        );
    }

    #[test]
    fn browser_return_uses_active_monitor_work_area_for_overflow() {
        let screen = WorkArea {
            left: -1280,
            top: 0,
            right: 0,
            bottom: 960,
        };
        let work = WorkArea { top: 40, ..screen };
        assert!(work.contains(PhysicalPosition::new(-125.0, 80.0)));
        assert_eq!(
            work.popup(screen, None, PhysicalSize::new(360, 244)),
            PhysicalPosition::new(-364, 44)
        );
        assert_eq!(
            screen.popup(screen, None, PhysicalSize::new(360, 244)),
            PhysicalPosition::new(-364, 712)
        );
    }
}
