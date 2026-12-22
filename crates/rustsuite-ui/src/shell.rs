//! What a tool asks of the shell. Until the app [`install`]s one, every call does nothing. The
//! calls that act run once the current update is over, so they work from anywhere on the UI thread.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::*;

pub trait Shell {
    fn main_window(&self) -> AnyWindowHandle;

    /// `name` is as `ToolModule::name` gives it; an unknown one does nothing.
    fn select_tool(&self, name: &str, cx: &mut App);

    /// "" when none. Also asked while the shell's own entities are being updated, so keep the
    /// answer where reading it cannot clash with an update.
    fn selected_tool(&self, cx: &App) -> String;

    fn select_tab(&self, tool: &str, tab: &str, cx: &mut App);

    fn launch_browser(&self, cx: &mut App);

    fn badge_tool(&self, name: &str, cx: &mut App);
}

struct Installed(Rc<dyn Shell>);

impl Global for Installed {}

pub fn install(shell: Rc<dyn Shell>, cx: &mut App) {
    cx.set_global(Installed(shell));
}

fn get(cx: &App) -> Option<Rc<dyn Shell>> {
    cx.try_global::<Installed>().map(|s| s.0.clone())
}

fn later(cx: &mut App, f: impl FnOnce(&dyn Shell, &mut App) + 'static) {
    cx.defer(move |cx| {
        if let Some(s) = get(cx) {
            f(&*s, cx);
        }
    });
}

/// To act on it, use [`with_main_window`].
pub fn main_window(cx: &App) -> Option<AnyWindowHandle> {
    get(cx).map(|s| s.main_window())
}

/// For code with no window at hand. Nothing happens when there is no main window.
pub fn with_main_window(cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
    cx.defer(move |cx| {
        if let Some(main) = main_window(cx) {
            main.update(cx, |_, window, cx| f(window, cx)).ok();
        }
    });
}

pub fn select_tool(name: &str, cx: &mut App) {
    let name = name.to_string();
    later(cx, move |s, cx| s.select_tool(&name, cx));
}

/// Put the unread dot on the tab of the tool `name`, until it is shown. The tab in front takes none.
pub fn badge_tool(name: &str, cx: &mut App) {
    let name = name.to_string();
    later(cx, move |s, cx| s.badge_tool(&name, cx));
}

type Opener = Rc<dyn Fn(&str, &mut Window, &mut App)>;

#[derive(Default)]
struct Openers(HashMap<&'static str, Opener>);

impl Global for Openers {}

/// `show` puts what has an id of its own in the tool `name`, such as a chat, on show there for [`open`].
pub fn opens(name: &'static str, cx: &mut App, show: impl Fn(&str, &mut Window, &mut App) + 'static) {
    cx.default_global::<Openers>().0.insert(name, Rc::new(show));
}

/// Bring the tool `name` to the front, with what has this `id` in it.
pub fn open(name: &'static str, id: &str, cx: &mut App) {
    select_tool(name, cx);
    let id = id.to_string();
    with_main_window(cx, move |window, cx| {
        let show = cx.try_global::<Openers>().and_then(|openers| openers.0.get(name).cloned());
        if let Some(show) = show {
            show(&id, window, cx);
        }
    });
}

pub fn select_tab(tool: &str, tab: &str, cx: &mut App) {
    let (tool, tab) = (tool.to_string(), tab.to_string());
    later(cx, move |s, cx| s.select_tab(&tool, &tab, cx));
}

pub fn selected_tool(cx: &App) -> String {
    get(cx).map(|s| s.selected_tool(cx)).unwrap_or_default()
}

pub fn launch_browser(cx: &mut App) {
    later(cx, |s, cx| s.launch_browser(cx));
}
