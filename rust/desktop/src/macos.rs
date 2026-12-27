use objc2::{
    DefinedClass, MainThreadOnly, define_class, msg_send, rc::Retained, runtime::ProtocolObject,
    sel,
};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSImage, NSPopover, NSPopoverBehavior, NSPopoverDelegate,
    NSRunningApplication, NSStatusBar, NSStatusBarButton, NSStatusItem, NSView, NSViewController,
    NSWorkspace, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSNotification, NSObject, NSObjectProtocol, NSRectEdge, NSSize, NSString,
    ns_string,
};
use std::cell::OnceCell;
use tauri::{AppHandle, WebviewWindow};

const WIDTH: f64 = 360.0;

thread_local! {
    static PANEL: OnceCell<Retained<PopoverController>> = const { OnceCell::new() };
}

struct Controls {
    _status_item: Retained<NSStatusItem>,
    button: Retained<NSStatusBarButton>,
    popover: Retained<NSPopover>,
    fixture: bool,
    webview: WebviewWindow,
}

define_class!(
    // NSObject has no additional subclassing requirements. AppKit owns all UI callbacks on the main thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Controls]
    struct PopoverController;

    unsafe impl NSObjectProtocol for PopoverController {}

    impl PopoverController {
        #[unsafe(method(togglePopover:))]
        fn toggle_popover(&self, _sender: &NSStatusBarButton) {
            if self.ivars().popover.isShown() {
                self.hide();
            } else {
                crate::prepare_panel(&self.ivars().webview, true);
            }
        }

        #[unsafe(method(workspaceActivated:))]
        fn workspace_activated(&self, _notification: &NSNotification) {
            let active = NSWorkspace::sharedWorkspace().frontmostApplication();
            if active.is_some_and(|app| !app.isEqual(Some(&NSRunningApplication::currentApplication()))) {
                self.hide();
            }
        }
    }

    unsafe impl NSPopoverDelegate for PopoverController {
        #[unsafe(method(popoverDidShow:))]
        fn popover_did_show(&self, _notification: &NSNotification) {
            crate::notify_panel_visibility(&self.ivars().webview, true);
            // Enter the document at its root. Tab can still reach the first real control.
            let _ = self.ivars().webview.eval("document.getElementById('shell')?.focus({ preventScroll: true })");
        }

        #[unsafe(method(popoverWillClose:))]
        fn popover_will_close(&self, _notification: &NSNotification) {
            self.ivars().button.highlight(false);
            crate::notify_panel_visibility(&self.ivars().webview, false);
        }
    }
);

impl PopoverController {
    fn show(&self) {
        let Controls {
            button, popover, ..
        } = self.ivars();
        if !popover.isShown() && button.window().is_some() {
            // The status item itself is the positioning view. AppKit handles screen and menu bar changes.
            popover.showRelativeToRect_ofView_preferredEdge(
                button.bounds(),
                button,
                NSRectEdge::MinY,
            );
            button.highlight(popover.isShown());
        }
    }

    fn hide(&self) {
        crate::cancel_open(&self.ivars().webview);
        let popover = &self.ivars().popover;
        if popover.isShown() {
            popover.close();
        }
    }

    fn badge(&self, available: bool, update_label: &str) {
        let Controls {
            button, fixture, ..
        } = self.ivars();
        let name = if available {
            ns_string!("arrow.down.circle")
        } else {
            ns_string!("play.tv")
        };
        let translated = available.then(|| NSString::from_str(update_label));
        let label = translated.as_deref().unwrap_or(if *fixture {
            ns_string!("ReelSignal Rust Fixture")
        } else {
            ns_string!("ReelSignal")
        });
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(name, Some(label));
        if let Some(image) = &image {
            image.setTemplate(true);
        }
        button.setImage(image.as_deref());
        button.setToolTip(Some(label));
        // This selector comes from NSAccessibility's informal protocol on NSView.
        unsafe {
            let _: () = msg_send![&**button, setAccessibilityLabel: label];
        }
    }
}

pub fn install(window: &WebviewWindow, fixture: bool) -> tauri::Result<()> {
    let webview_window = window.clone();
    window.with_webview(move |webview| {
        let mtm = MainThreadMarker::new().expect("Tauri calls with_webview on the main thread");
        // Tauri owns this WKWebView and guarantees its lifetime here. Retaining the NSView
        // superclass keeps it alive while it moves into the native popover's view hierarchy.
        let view =
            unsafe { Retained::retain(webview.inner().cast::<NSView>()) }.expect("WKWebView");
        let host = NSViewController::new(mtm);
        let size = NSSize::new(WIDTH, 265.0);
        let frame = |size| objc2_foundation::NSRect::new(objc2_foundation::NSPoint::ZERO, size);
        let content = NSView::new(mtm);
        content.setFrame(frame(size));
        view.removeFromSuperview();
        view.setFrame(content.bounds());
        view.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        content.addSubview(&view);
        host.setView(&content);

        let popover = NSPopover::new(mtm);
        popover.setContentViewController(Some(&host));
        popover.setContentSize(size);
        popover.setBehavior(NSPopoverBehavior::Transient);
        // -2 is AppKit's NSStatusItemSquareLength constant, imported as a C macro.
        let status_item = NSStatusBar::systemStatusBar().statusItemWithLength(-2.0);
        let button = status_item.button(mtm).expect("NSStatusItem button");
        let controller = PopoverController::alloc(mtm).set_ivars(Controls {
            _status_item: status_item,
            button,
            popover,
            fixture,
            webview: webview_window,
        });
        // NSObject's init returns the initialized instance with the ivars above.
        let controller: Retained<PopoverController> = unsafe { msg_send![super(controller), init] };
        let Controls {
            button, popover, ..
        } = controller.ivars();
        popover.setDelegate(Some(ProtocolObject::from_ref(&*controller)));
        // The retained main-thread controller implements both selectors with the expected signatures.
        unsafe {
            button.setTarget(Some(&controller));
            button.setAction(Some(sel!(togglePopover:)));
            NSWorkspace::sharedWorkspace()
                .notificationCenter()
                .addObserver_selector_name_object(
                    &controller,
                    sel!(workspaceActivated:),
                    Some(NSWorkspaceDidActivateApplicationNotification),
                    None,
                );
        }
        controller.badge(false, "ReelSignal");
        PANEL.with(|panel| assert!(panel.set(controller).is_ok()));
    })
}

fn on_panel(app: &AppHandle, action: impl FnOnce(&PopoverController) + Send + 'static) {
    let _ = app.run_on_main_thread(move || {
        PANEL.with(|panel| {
            if let Some(controller) = panel.get() {
                action(controller);
            }
        });
    });
}

pub fn show(app: &AppHandle) {
    on_panel(app, |controller| {
        if !controller.ivars().popover.isShown() {
            crate::prepare_panel(&controller.ivars().webview, false);
        }
    });
}

pub fn present(height: u32) {
    PANEL.with(|panel| {
        if let Some(controller) = panel.get() {
            controller
                .ivars()
                .popover
                .setContentSize(NSSize::new(WIDTH, f64::from(height)));
            controller.show();
        }
    });
}

pub fn hide(app: &AppHandle) {
    on_panel(app, PopoverController::hide);
}

pub fn resize(app: &AppHandle, height: u32) {
    on_panel(app, move |controller| {
        controller
            .ivars()
            .popover
            .setContentSize(NSSize::new(WIDTH, f64::from(height)));
    });
}

pub fn badge(app: &AppHandle, available: bool, update_label: String) {
    on_panel(app, move |controller| {
        controller.badge(available, &update_label)
    });
}
