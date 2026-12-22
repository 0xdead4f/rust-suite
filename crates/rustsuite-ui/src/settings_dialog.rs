//! How tools reach the Settings window: the panes they register, launcher tabs and the settings
//! menus. The app [`install`]s the window; until then these do nothing.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;
use rustsuite_core::ui::SettingsDialog;

use crate::glyphs;
use crate::theme::flat_tabbed_pane::FlatTab;
use crate::theme::palette;
use crate::tool::Tab;

/// Run each time a newly opened Settings window first shows the page.
pub type Pane = Rc<dyn Fn(&mut Window, &mut App) -> AnyView>;

#[derive(Default)]
struct Panes(HashMap<String, Pane>);

impl Global for Panes {}

/// Build a fresh view in the window given: one kept from `tabs` has subscriptions that belong to
/// the main window. Return a `SettingsPage`'s entity itself, not a view around it, so "Restore
/// defaults" finds it.
pub fn register(category: &str, pane: impl Fn(&mut Window, &mut App) -> AnyView + 'static, cx: &mut App) {
    debug_assert!(SettingsDialog::PAGES.iter().any(|page| page.registered.unwrap_or(page.name) == category), "no page of the dialog shows {category}");
    cx.default_global::<Panes>().0.insert(category.to_string(), Rc::new(pane));
}

pub fn registered(category: &str, cx: &App) -> Option<Pane> {
    cx.try_global::<Panes>()?.0.get(category).cloned()
}

pub trait SettingsWindow {
    /// Open the one window, or bring the open one forward, at `category`: a name ("Proxy") or a
    /// page path ("User interface > Message editor"). Called once the current update is over.
    fn open(&self, near: Option<AnyWindowHandle>, category: Option<&str>, cx: &mut App);

    /// Says how many pages it restored over the main window, whichever window the menu is in.
    fn restore_defaults(&self, prefixes: &[&str], window: &mut Window, cx: &mut App);

    fn load(&self, window: &mut Window, cx: &mut App);

    /// `kind` is "user" or "project".
    fn save(&self, kind: &str, window: &mut Window, cx: &mut App);
}

struct Installed(Rc<dyn SettingsWindow>);

impl Global for Installed {}

pub fn install(window: Rc<dyn SettingsWindow>, cx: &mut App) {
    cx.set_global(Installed(window));
}

fn installed(cx: &App) -> Option<Rc<dyn SettingsWindow>> {
    cx.try_global::<Installed>().map(|w| w.0.clone())
}

/// The window opens once the current update is over.
pub fn open(near: Option<&Window>, category: Option<&str>, cx: &mut App) {
    let (near, category) = (near.map(|w| w.window_handle()), category.map(str::to_string));
    cx.defer(move |cx| {
        if let Some(w) = installed(cx) {
            w.open(near, category.as_deref(), cx);
        }
    });
}

/// A tab that opens Settings at `category` when chosen, instead of showing a page.
pub fn launcher(title: &str, category: &str, cx: &mut App) -> Tab {
    Tab { launch: Some(category.to_string().into()), ..Tab::new(title.to_string(), cx.new(|_| Empty)) }
}

/// A launcher shows a gear and is parted from the tab before it.
pub fn strip_tab(tab: &Tab) -> FlatTab {
    let t = FlatTab::new(tab.title.clone());
    if tab.launch.is_some() { t.icon(glyphs::gear(18.0, palette().text)).divided(true) } else { t }
}

/// True when `tab` is a launcher: Settings opens and the strip stays on the tab it showed.
pub fn launch(tab: &Tab, window: &Window, cx: &mut App) -> bool {
    let Some(category) = &tab.launch else { return false };
    open(Some(window), Some(category), cx);
    true
}

fn item(label: &'static str, run: impl Fn(&dyn SettingsWindow, &mut Window, &mut App) + 'static) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(move |_, window, cx| {
        if let Some(w) = installed(cx) {
            run(&*w, window, cx);
        }
    })
}

fn restore(label: &'static str, prefixes: &'static [&'static str]) -> PopupMenuItem {
    item(label, move |w, window, cx| w.restore_defaults(prefixes, window, cx))
}

pub fn user_settings_menu(menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    menu.submenu("User settings", window, cx, |m, _, _| {
        m.item(restore("Restore defaults", &["AI Agent", "User interface", "Suite", "Tools"]))
            .item(item("Load user settings", |w, window, cx| w.load(window, cx)))
            .item(item("Save user settings", |w, window, cx| w.save("user", window, cx)))
    })
}

pub fn project_settings_menu(menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    menu.submenu("Project settings", window, cx, |m, window, cx| {
        m.submenu("Restore defaults", window, cx, |m, _, _| {
            m.item(restore("All", &["Project", "Network", "Tools"]))
                .item(restore("Target", &["Project > Scope"]))
                .item(restore("Proxy", &["Tools > Proxy"]))
                .item(restore("Repeater", &["Tools > Repeater"]))
                .item(restore("Logging", &["Project > Logging"]))
                .item(restore("Other project settings", &["Project", "Network"]))
        })
        .item(item("Load project settings", |w, window, cx| w.load(window, cx)))
        .item(item("Save project settings", |w, window, cx| w.save("project", window, cx)))
    })
}
