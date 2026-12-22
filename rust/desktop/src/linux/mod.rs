pub mod panel;

use crate::{show, tray_image};
use gtk::gio::{self, BusNameWatcherFlags, BusType, DBusCallFlags, DBusConnection, DBusNodeInfo};
use gtk::glib::{
    self,
    variant::{ObjectPath, ToVariant},
};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Manager, PhysicalPosition};

const PATH: &str = "/StatusNotifierItem";
const INTERFACE: &str = "org.kde.StatusNotifierItem";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";

const ITEM: &str = r#"
<node>
  <interface name="org.kde.StatusNotifierItem">
    <method name="Activate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="SecondaryActivate"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="ContextMenu"><arg type="i" direction="in"/><arg type="i" direction="in"/></method>
    <method name="Scroll"><arg type="i" direction="in"/><arg type="s" direction="in"/></method>
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <signal name="NewIcon"/>
    <signal name="NewTitle"/>
    <signal name="NewToolTip"/>
  </interface>
</node>
"#;

struct Tray {
    connection: DBusConnection,
    update: AtomicBool,
}

pub fn install(app: &AppHandle, demo: bool) -> Result<(), glib::Error> {
    let connection = gio::bus_get_sync(BusType::Session, gio::Cancellable::NONE)?;
    let item = DBusNodeInfo::for_xml(ITEM)?;
    let interface = item.lookup_interface(INTERFACE).expect("tray interface");
    let activate = app.clone();
    let properties = app.clone();
    connection
        .register_object(PATH, &interface)
        .method_call(move |_, _, _, _, method, parameters, call| {
            if matches!(method, "Activate" | "SecondaryActivate" | "ContextMenu") {
                let anchor = parameters
                    .get::<(i32, i32)>()
                    .filter(|&(x, y)| (x, y) != (0, 0))
                    .map(|(x, y)| PhysicalPosition::new(f64::from(x), f64::from(y)));
                show(&activate, anchor, true);
            }
            call.return_value(None);
        })
        .property(move |_, _, _, _, property| {
            let update = properties.state::<Tray>().update.load(Ordering::Relaxed);
            let title = if update {
                crate::locale::text(
                    &properties.state::<crate::Handle>().snapshot(),
                    "ReelSignal update available",
                )
            } else if demo {
                "ReelSignal (fixture)".to_owned()
            } else {
                "ReelSignal".to_owned()
            };
            match property {
                "Category" => "ApplicationStatus".to_variant(),
                "Id" => "org.valhalladev.ReelSignal".to_variant(),
                "Title" => title.to_variant(),
                "Status" => "Active".to_variant(),
                "IconName" => "".to_variant(),
                "IconPixmap" => pixmaps(update).to_variant(),
                "ToolTip" => ("", Vec::<(i32, i32, Vec<u8>)>::new(), title, "").to_variant(),
                "ItemIsMenu" => false.to_variant(),
                "Menu" => ObjectPath::try_from("/NO_DBUSMENU").unwrap().to_variant(),
                _ => unreachable!("unknown tray property"),
            }
        })
        .build()?;
    app.manage(Tray {
        connection: connection.clone(),
        update: AtomicBool::new(false),
    });

    // Register again if the desktop shell starts late or restarts.
    gio::bus_watch_name_on_connection(
        &connection,
        WATCHER,
        BusNameWatcherFlags::NONE,
        |bus, _, owner| {
            bus.call(
                Some(owner),
                WATCHER_PATH,
                WATCHER,
                "RegisterStatusNotifierItem",
                Some(&(PATH,).to_variant()),
                None,
                DBusCallFlags::NONE,
                2000,
                gio::Cancellable::NONE,
                |result| {
                    if let Err(error) = result {
                        eprintln!("ReelSignal could not register its system tray icon: {error}");
                    }
                },
            );
        },
        |_, _| {},
    );
    Ok(())
}

fn pixmaps(update: bool) -> Vec<(i32, i32, Vec<u8>)> {
    if !update && let Ok(loader) = gtk::gdk_pixbuf::PixbufLoader::with_type("svg") {
        use gtk::gdk_pixbuf::prelude::PixbufLoaderExt;
        const ICON: &[u8] = include_bytes!("../../icons/tray-linux.svg");
        loader.set_size(48, 48);
        if loader.write(ICON).and_then(|()| loader.close()).is_ok()
            && let Some(pixbuf) = loader.pixbuf().filter(|pixbuf| pixbuf.has_alpha())
        {
            let rgba = pixbuf.read_pixel_bytes();
            let mut argb = Vec::with_capacity(48 * 48 * 4);
            for row in rgba.chunks(pixbuf.rowstride() as usize) {
                for pixel in row.as_chunks::<4>().0.iter().take(pixbuf.width() as usize) {
                    argb.extend_from_slice(&[pixel[3], pixel[0], pixel[1], pixel[2]]);
                }
            }
            return vec![(pixbuf.width(), pixbuf.height(), argb)];
        }
    }
    let image = tray_image(update);
    // The StatusNotifier wire format sends alpha first, in network byte order.
    let argb = image
        .rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]])
        .collect();
    vec![(image.width() as i32, image.height() as i32, argb)]
}

pub fn badge(app: &AppHandle, available: bool) {
    if let Some(tray) = app.try_state::<Tray>()
        && tray.update.swap(available, Ordering::Relaxed) != available
    {
        for signal in ["NewIcon", "NewTitle", "NewToolTip"] {
            let _ = tray
                .connection
                .emit_signal(None, PATH, INTERFACE, signal, None);
        }
    }
}
