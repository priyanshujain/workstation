use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use objc2_app_kit::NSWorkspace;
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::{
    AppHandle, Emitter, LogicalPosition, Manager, TitleBarStyle, WebviewUrl, WebviewWindowBuilder,
    Wry,
};

const LABEL: &str = "main";
const QUIT: &str = "quit";
const HOME: &str = "home";
const FIXED_PAGES: [&str; 5] = [HOME, "system", "apps", "disk", "resources"];
const JOB_PAGE: &str = "job-";
const DISK_KIND_PAGE: &str = "disk-";
const APP_PAGE: &str = "app-";
const LONGEST_PAGE: usize = 256;

#[derive(Default)]
pub struct RequestedPage(Mutex<Option<String>>);

pub fn open(app: &AppHandle) {
    if app.get_webview_window(LABEL).is_some() {
        let _ = app.emit_to(LABEL, "opened", ());
        show(app);
    } else {
        create(app);
    }
}

pub fn open_home(app: &AppHandle) {
    requested_page(app).replace(HOME.into());
    open(app);
}

#[derive(Serialize, Deserialize, Default)]
pub struct Place {
    device: String,
    page: String,
}

pub fn opening_page(app: &AppHandle) -> Place {
    let mut place: Place = std::fs::read(remembered())
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default();
    if let Some(page) = requested_page(app).take() {
        place.page = page;
    }
    if !is_page(&place.page) {
        place.page = HOME.into();
    }
    place
}

pub fn remember_page(place: &Place) -> Result<(), String> {
    if !is_page(&place.page) {
        return Err(format!("{} is not a page", place.page));
    }
    let path = remembered();
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    }
    let place = serde_json::to_vec(place).map_err(|error| error.to_string())?;
    std::fs::write(path, place).map_err(|error| error.to_string())
}

pub fn is_page(page: &str) -> bool {
    let job = page
        .strip_prefix(JOB_PAGE)
        .is_some_and(|name| !name.is_empty() && !name.contains('/') && !name.starts_with('.'));
    let kind = page
        .strip_prefix(DISK_KIND_PAGE)
        .is_some_and(|name| !name.trim().is_empty() && !name.contains('/'));
    let app = page
        .strip_prefix(APP_PAGE)
        .is_some_and(|key| !key.trim().is_empty());
    page.len() <= LONGEST_PAGE && (job || kind || app || FIXED_PAGES.contains(&page))
}

fn remembered() -> PathBuf {
    wsctl_core::paths::state("settings-page")
}

fn requested_page(app: &AppHandle) -> MutexGuard<'_, Option<String>> {
    app.state::<RequestedPage>()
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
        .title("Workstation Settings")
        .inner_size(840.0, 640.0)
        .min_inner_size(700.0, 460.0)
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
    let quit = MenuItem::with_id(app, QUIT, "Quit Workstation", true, Some("Cmd+Q"))?;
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

pub fn on_shortcut(app: &AppHandle, id: &str) {
    if id == QUIT {
        app.exit(0);
    }
}
