//! The UI half of a tool, on the UI thread only. The core half, `rustsuite_core::core::ToolModule`,
//! is `Send + Sync` and called from any thread.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::*;
use rustsuite_core::core::ToolModule;

pub struct Tab {
    pub title: SharedString,
    pub view: AnyView,
    /// Set on a [`settings_dialog::launcher`](crate::settings_dialog::launcher): choosing the tab
    /// opens Settings at this category instead of showing `view`.
    pub launch: Option<SharedString>,
}

impl Tab {
    pub fn new(title: impl Into<SharedString>, view: impl Into<AnyView>) -> Self {
        Tab { title: title.into(), view: view.into(), launch: None }
    }
}

/// Run each time the menu opens.
pub type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

#[derive(Clone)]
pub struct Menu {
    pub title: SharedString,
    pub build: MenuBuilder,
}

impl Menu {
    pub fn new(title: impl Into<SharedString>, build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        Menu { title: title.into(), build: Rc::new(build) }
    }
}

/// The shell registers every `module()`, calls `init` on each, then `tabs` on each, then `menus`.
pub trait ToolUi {
    /// The same `Arc` on every call.
    fn module(&self) -> Arc<dyn ToolModule>;

    /// Asked once, after every tool's `init`. This is the tool's first call with `cx`, so register
    /// its Settings panes here.
    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab>;

    /// Asked again whenever the shell rebuilds the bar, so make it cheap.
    fn menus(&self) -> Vec<Menu> {
        Vec::new()
    }

    /// Carry out the hotkey action `name` when it is one of this tool's own, else answer false.
    /// `shown` is the tool's inner tab on show, while the tool is the one in front.
    fn hotkey(&self, _name: &str, _shown: Option<usize>, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }

    /// Force an inner tab bar even with a single tab.
    fn always_tabbed(&self) -> bool {
        false
    }
}
