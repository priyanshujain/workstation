use std::cell::{OnceCell, RefCell};
use std::time::Duration;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAutoresizingMaskOptions, NSBezierPath, NSColor, NSFont, NSImage,
    NSLayoutAttribute, NSLayoutConstraintOrientation, NSMenu, NSMenuDelegate, NSMenuItem,
    NSStackView, NSStackViewGravity, NSStatusBar, NSStatusItem, NSTextField,
    NSUserInterfaceLayoutOrientation, NSVariableStatusItemLength, NSView,
};
use objc2_foundation::{
    NSArray, NSData, NSEdgeInsets, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};
use tauri::AppHandle;

use device::disk_usage::DiskUsage;

use crate::fleet::{self, Attention};
use crate::window;

const WIDTH: f64 = 290.0;
const BAR_HEIGHT: f64 = 6.0;
const COLOURED_KINDS: usize = 3;
const WATCH_EVERY: Duration = Duration::from_secs(5);

thread_local! {
    static TRAY: OnceCell<Tray> = const { OnceCell::new() };
}

struct Tray {
    item: Retained<NSStatusItem>,
    controller: Retained<Controller>,
}

struct State {
    app: AppHandle,
    disk: Retained<NSMenuItem>,
    attention: RefCell<Option<String>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "WorkstationTray"]
    #[ivars = State]
    struct Controller;

    unsafe impl NSObjectProtocol for Controller {}

    unsafe impl NSMenuDelegate for Controller {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            self.fill(menu);
            refresh(&self.ivars().app);
        }
    }

    impl Controller {
        #[unsafe(method(openSettings:))]
        fn open_settings(&self, _sender: &AnyObject) {
            window::open(&self.ivars().app);
        }

        #[unsafe(method(openHome:))]
        fn open_home(&self, _sender: &AnyObject) {
            window::open_home(&self.ivars().app);
        }

        #[unsafe(method(quit:))]
        fn quit(&self, _sender: &AnyObject) {
            self.ivars().app.exit(0);
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "WorkstationDiskBar"]
    #[ivars = Vec<(Retained<NSColor>, u64)>]
    struct DiskBar;

    impl DiskBar {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let bounds = self.bounds();
            let radius = bounds.size.height / 2.0;
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, radius, radius)
                .addClip();
            let total: u64 = self.ivars().iter().map(|(_, bytes)| bytes).sum();
            let mut left = 0.0;
            for (colour, bytes) in self.ivars() {
                let width = bounds.size.width * *bytes as f64 / total.max(1) as f64;
                colour.setFill();
                NSBezierPath::fillRect(NSRect::new(
                    NSPoint::new(left, 0.0),
                    NSSize::new((width - 1.0).max(0.0), bounds.size.height),
                ));
                left += width;
            }
        }
    }
);

pub fn create(app: &AppHandle) {
    let mtm = MainThreadMarker::new().expect("the tray is created on the main thread");
    let state = State {
        app: app.clone(),
        disk: NSMenuItem::new(mtm),
        attention: RefCell::default(),
    };
    let controller: Retained<Controller> =
        unsafe { msg_send![super(Controller::alloc(mtm).set_ivars(state)), init] };
    controller
        .ivars()
        .disk
        .setTitle(&NSString::from_str("Disk"));
    show_disk(&controller, None);

    let menu = NSMenu::new(mtm);
    menu.setDelegate(Some(objc2::runtime::ProtocolObject::from_ref(&*controller)));

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    item.setMenu(Some(&menu));
    let tray = Tray { item, controller };
    tray.show_remote_docker(false);
    TRAY.with(|shown| shown.set(tray).ok());
    refresh(app);
    watch_remote_docker(app);
}

fn watch_remote_docker(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut was_down = false;
        loop {
            if let Some(down) = device::remote_docker_is_down()
                && down != was_down
            {
                was_down = down;
                on_tray(&app, move |tray| tray.show_remote_docker(down));
                refresh(&app);
            }
            std::thread::sleep(WATCH_EVERY);
        }
    });
}

fn refresh(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let usage = DiskUsage::read();
        let items = [fleet::attention_here(), fleet::last_attention_elsewhere()].concat();
        let line = attention_line(&items);
        on_tray(&app, move |tray| {
            show_disk(&tray.controller, Some(&usage));
            tray.show_attention(line);
        });
        let elsewhere = fleet::attention_elsewhere();
        let line = attention_line(&[fleet::attention_here(), elsewhere].concat());
        on_tray(&app, move |tray| tray.show_attention(line));
    });
}

fn on_tray(app: &AppHandle, act: impl FnOnce(&Tray) + Send + 'static) {
    let _ = app.run_on_main_thread(move || {
        TRAY.with(|tray| {
            if let Some(tray) = tray.get() {
                act(tray);
            }
        });
    });
}

fn show_disk(controller: &Controller, usage: Option<&DiskUsage>) {
    let view = disk_view(usage, controller.mtm());
    controller.ivars().disk.setView(Some(&view));
}

impl Tray {
    fn show_remote_docker(&self, down: bool) {
        let (icon, tip) = if down {
            (
                &include_bytes!("../icons/tray-alert.png")[..],
                "Workstation: Remote Docker is down",
            )
        } else {
            (&include_bytes!("../icons/tray.png")[..], "Workstation")
        };
        let Some(button) = self.item.button(self.controller.mtm()) else {
            return;
        };
        let icon = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(icon))
            .expect("the tray icon is a PNG");
        icon.setSize(NSSize::new(22.0, 22.0));
        icon.setTemplate(true);
        button.setImage(Some(&icon));
        button.setToolTip(Some(&NSString::from_str(tip)));
        button.setAccessibilityLabel(Some(&NSString::from_str(tip)));
    }

    fn show_attention(&self, line: Option<String>) {
        let state = self.controller.ivars();
        if *state.attention.borrow() == line {
            return;
        }
        state.attention.replace(line);
        if let Some(menu) = self.item.menu(self.controller.mtm()) {
            self.controller.fill(&menu);
        }
    }
}

impl Controller {
    fn fill(&self, menu: &NSMenu) {
        let mtm = self.mtm();
        menu.removeAllItems();
        menu.addItem(&self.ivars().disk);
        menu.addItem(&NSMenuItem::separatorItem(mtm));

        if let Some(line) = &*self.ivars().attention.borrow() {
            menu.addItem(&self.action(line, sel!(openHome:), ""));
            menu.addItem(&NSMenuItem::separatorItem(mtm));
        }

        menu.addItem(&self.action("Settings…", sel!(openSettings:), ","));
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&self.action("Quit Workstation", sel!(quit:), "q"));
    }

    fn action(&self, title: &str, action: objc2::runtime::Sel, key: &str) -> Retained<NSMenuItem> {
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(self.mtm()),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            )
        };
        unsafe { item.setTarget(Some(self)) };
        item
    }
}

fn attention_line(items: &[Attention]) -> Option<String> {
    let urgent: Vec<_> = items.iter().filter(|item| item.urgent).collect();
    match urgent.as_slice() {
        [] => None,
        [only] => Some(only.title.clone()),
        many => Some(format!("{} things need attention", many.len())),
    }
}

fn disk_view(usage: Option<&DiskUsage>, mtm: MainThreadMarker) -> Retained<NSStackView> {
    let space = usage.and_then(|usage| usage.space.as_ref());
    let kinds = usage
        .and_then(|usage| usage.measurement.as_ref())
        .map_or(&[][..], |measurement| &measurement.kinds);
    let coloured: Vec<_> = kind_colours().into_iter().zip(kinds).collect();

    let summary = row(mtm, 8.0);
    let used = space.map_or("Disk usage unavailable".into(), |space| {
        format!("{} of {} used", space.used.text, space.total.text)
    });
    let free = space.map_or(String::new(), |space| format!("{} free", space.free.text));
    let size = NSFont::systemFontSize();
    summary.addView_inGravity(
        &label(&used, size, &NSColor::labelColor(), mtm),
        NSStackViewGravity::Leading,
    );
    summary.addView_inGravity(
        &label(&free, size, &NSColor::secondaryLabelColor(), mtm),
        NSStackViewGravity::Trailing,
    );

    let column = row(mtm, 7.0);
    column.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    column.setAlignment(NSLayoutAttribute::Width);
    column.setEdgeInsets(NSEdgeInsets {
        top: 5.0,
        left: 16.0,
        bottom: 6.0,
        right: 16.0,
    });
    column.addArrangedSubview(&summary);
    if let Some(space) = space {
        let shown: u64 = coloured.iter().map(|(_, kind)| kind.size.bytes).sum();
        let mut parts: Vec<_> = coloured
            .iter()
            .map(|(colour, kind)| (colour.clone(), kind.size.bytes))
            .collect();
        parts.push((
            NSColor::systemGrayColor(),
            space.used.bytes.saturating_sub(shown),
        ));
        parts.push((NSColor::quaternaryLabelColor(), space.free.bytes));
        column.addArrangedSubview(&disk_bar(parts, mtm));
    }
    if !coloured.is_empty() {
        let legend = row(mtm, 12.0);
        for (colour, kind) in &coloured {
            let entry = row(mtm, 4.0);
            entry.setHuggingPriority_forOrientation(
                999.0,
                NSLayoutConstraintOrientation::Horizontal,
            );
            let small = NSFont::smallSystemFontSize();
            entry.addArrangedSubview(&label("●", 8.0, colour, mtm));
            entry.addArrangedSubview(&label(
                &kind.name,
                small,
                &NSColor::secondaryLabelColor(),
                mtm,
            ));
            legend.addView_inGravity(&entry, NSStackViewGravity::Leading);
        }
        column.addArrangedSubview(&legend);
    }
    let spoken: Vec<_> = [used, free]
        .into_iter()
        .chain(
            coloured
                .iter()
                .map(|(_, kind)| format!("{} {}", kind.name, kind.size.text)),
        )
        .filter(|text| !text.is_empty())
        .collect();
    column.setAccessibilityElement(true);
    column.setAccessibilityLabel(Some(&NSString::from_str(&spoken.join(", "))));
    // SAFETY: an empty array holds no elements of a wrong type.
    unsafe { column.setAccessibilityChildren(Some(&NSArray::new())) };
    column.setFrameSize(NSSize::new(WIDTH, column.fittingSize().height));
    column.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
    column
}

fn disk_bar(parts: Vec<(Retained<NSColor>, u64)>, mtm: MainThreadMarker) -> Retained<DiskBar> {
    let bar: Retained<DiskBar> = unsafe {
        msg_send![super(DiskBar::alloc(mtm).set_ivars(parts)), initWithFrame: NSRect::ZERO]
    };
    bar.heightAnchor()
        .constraintEqualToConstant(BAR_HEIGHT)
        .setActive(true);
    bar
}

fn kind_colours() -> [Retained<NSColor>; COLOURED_KINDS] {
    [[37, 125, 224], [244, 114, 48], [0, 184, 148]].map(|[red, green, blue]: [u8; 3]| {
        NSColor::colorWithSRGBRed_green_blue_alpha(
            f64::from(red) / 255.0,
            f64::from(green) / 255.0,
            f64::from(blue) / 255.0,
            1.0,
        )
    })
}

fn row(mtm: MainThreadMarker, spacing: f64) -> Retained<NSStackView> {
    let row = NSStackView::stackViewWithViews(&NSArray::new(), mtm);
    row.setSpacing(spacing);
    row
}

fn label(text: &str, size: f64, colour: &NSColor, mtm: MainThreadMarker) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFont(Some(&NSFont::systemFontOfSize(size)));
    label.setTextColor(Some(colour));
    label
}
