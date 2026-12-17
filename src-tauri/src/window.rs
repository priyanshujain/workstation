use std::sync::{Mutex, MutexGuard};

use objc2_app_kit::NSWorkspace;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, Manager, TitleBarStyle, WebviewUrl, WebviewWindowBuilder,
    Wry,
};

use crate::tray;

const LABEL: &str = "main";
const QUIT: &str = "quit";

#[derive(Serialize)]
pub struct TaskRequest {
    name: Option<String>,
}

#[derive(Default)]
pub struct RequestedTask(Mutex<Option<TaskRequest>>);

pub fn open(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        let _ = app.emit_to(LABEL, "opened", ());
        show(app);
    } else {
        create(app);
    }
}

pub fn open_tasks(app: &AppHandle, name: Option<String>) {
    requested_task(app).replace(TaskRequest { name });
    open(app);
}

pub fn take_requested_task(app: &AppHandle) -> Option<TaskRequest> {
    requested_task(app).take()
}

fn requested_task(app: &AppHandle) -> MutexGuard<'_, Option<TaskRequest>> {
    app.state::<RequestedTask>()
        .inner()
        .0
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn create(app: &AppHandle) {
    let translucent =
        !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency();
    let mut window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::default())
        .title("Workstation")
        .inner_size(780.0, 600.0)
        .min_inner_size(620.0, 420.0)
        .center()
        .visible(false)
        .incognito(true)
        .title_bar_style(TitleBarStyle::Overlay)
        .hidden_title(true)
        .traffic_light_position(LogicalPosition::new(18.0, 25.0))
        .transparent(translucent);
    if translucent {
        window = window.effects(
            EffectsBuilder::new()
                .effects([Effect::LiquidGlassRegular, Effect::Sidebar])
                .state(EffectState::FollowsWindowActiveState)
                .build(),
        );
    }
    if let Err(error) = window.build() {
        eprintln!("the Workstation window failed to open: {error}");
    }
}

pub fn shortcuts(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let quit = MenuItem::with_id(app, QUIT, "Quit Workstation…", true, Some("Cmd+Q"))?;
    Menu::with_items(
        app,
        &[&Submenu::with_items(
            app,
            "Workstation",
            true,
            &[
                &PredefinedMenuItem::copy(app, None)?,
                &PredefinedMenuItem::minimize(app, None)?,
                &PredefinedMenuItem::close_window(app, None)?,
                &quit,
            ],
        )?],
    )
}

pub fn on_shortcut(id: &str) {
    if id == QUIT {
        tray::ask_to_quit();
    }
}
