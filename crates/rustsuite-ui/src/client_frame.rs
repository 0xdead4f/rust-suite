//! The frame a window gets where the desktop draws none. On Linux, when the compositor leaves the
//! decorations to the app (GNOME on Wayland): a bar with the title and the buttons, inside the
//! border, shadow and resize edges of the kit. On Windows: the bar of a window that merges it into
//! the title bar. It also draws the Windows caption light or dark with the theme.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::base::{Root, RootPlugin};
use gpui_kit::component::{TITLE_BAR_HEIGHT, TitleBar, v_flex, window_paddings};
use gpui_kit::*;
use rustsuite_core::core::os;

use crate::theme::{self, palette};
use crate::ui::{self, UiFont as _};

type Closer = Rc<dyn Fn(&mut Window, &mut App) -> bool>;

/// What closing each window runs: GPUI keeps the close box's answer to itself.
#[derive(Default)]
struct Closers(HashMap<WindowId, Closer>);

impl Global for Closers {}

pub struct ClientFrame {
    title: SharedString,
    /// Draw the bar where the OS draws none.
    bar: bool,
    /// What the Windows caption was last drawn as.
    dark: Option<bool>,
    _appearance: Subscription,
}

/// Before any window opens, and before the kit's own init: the plugin added last draws outermost,
/// and the kit's frame goes around the bar.
pub(crate) fn init(cx: &mut App) {
    Root::register_plugin(cx, |window, _| ClientFrame {
        title: SharedString::default(),
        bar: false,
        dark: None,
        // Windows redraws the caption in the system's mode when that changes.
        _appearance: window.observe_window_appearance(|window, _| os::set_dark_caption(&*window, theme::is_dark())),
    });
    cx.on_window_closed(|cx, id| {
        cx.default_global::<Closers>().0.remove(&id);
    })
    .detach();
}

/// Whether the frame draws the bar: asked for, where the window has no title bar of the OS.
pub fn shows_bar(asked: bool, client_decorated: bool) -> bool {
    asked && (client_decorated || cfg!(windows))
}

impl Render for ClientFrame {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl RootPlugin for ClientFrame {
    fn prepare(&mut self, window: &mut Window, _: &mut Context<Self>) {
        let dark = theme::is_dark();
        if self.dark != Some(dark) {
            self.dark = Some(dark);
            os::set_dark_caption(&*window, dark);
        }
    }

    fn decorate(&self, surface: AnyElement, _: &Root, window: &mut Window, _: &mut App) -> impl IntoElement {
        if !shows_bar(self.bar, matches!(window.window_decorations(), Decorations::Client { .. })) {
            return surface;
        }
        v_flex().size_full().child(title_bar(self.title.clone())).child(div().flex_1().min_h_0().child(surface)).into_any_element()
    }

    fn has_open_layers(&self, _: &App) -> bool {
        false
    }
}

fn title_bar(title: SharedString) -> TitleBar {
    TitleBar::new().on_close_window(|_, window, cx| close(window, cx)).child(div().plain_font().text_color(palette().text).whitespace_nowrap().child(ui::text(title)))
}

fn plugin(window: &Window, cx: &App) -> Option<Entity<ClientFrame>> {
    window.root::<Root>().flatten()?.read(cx).plugin::<ClientFrame>()
}

/// The window's title, on the frame's bar too.
pub fn set_title(window: &mut Window, title: &str, cx: &mut App) {
    match plugin(window, cx) {
        Some(f) if f.read(cx).title.as_ref() == title => {}
        Some(f) => {
            window.set_window_title(title);
            f.update(cx, |f, cx| {
                f.title = SharedString::from(title.to_string());
                cx.notify();
            });
        }
        None => window.set_window_title(title),
    }
}

/// The frame draws this window's bar wherever the OS draws none.
pub fn show_bar(window: &Window, cx: &mut App) {
    if let Some(f) = plugin(window, cx) {
        f.update(cx, |f, cx| {
            f.bar = true;
            cx.notify();
        });
    }
}

/// Grows a window the app decorates by what the frame and its bar take of the size asked for.
pub(crate) fn make_room(window: &mut Window) {
    if matches!(window.window_decorations(), Decorations::Client { .. }) {
        let (pad, border, asked) = (window_paddings(window), px(2.), window.bounds().size);
        window.resize(size(asked.width + pad.left + pad.right + border, asked.height + pad.top + pad.bottom + border + TITLE_BAR_HEIGHT));
    }
}

/// Instead of `Window::on_window_should_close`, so that the frame's close button asks `f` too.
pub fn on_close(window: &Window, cx: &mut App, f: impl Fn(&mut Window, &mut App) -> bool + 'static) {
    let f: Closer = Rc::new(f);
    let asked = f.clone();
    window.on_window_should_close(cx, move |window, cx| asked(window, cx));
    cx.default_global::<Closers>().0.insert(window.window_handle().window_id(), f);
}

/// What the close box does: closes the window unless its [`on_close`] says no.
pub fn close(window: &mut Window, cx: &mut App) {
    let closer = cx.try_global::<Closers>().and_then(|c| c.0.get(&window.window_handle().window_id()).cloned());
    if closer.is_none_or(|f| f(window, cx)) {
        window.remove_window();
    }
}

#[cfg(test)]
mod tests {
    use super::{make_room, shows_bar};
    use crate::testing;
    use gpui_kit::{AppContext as _, Decorations, Empty, TestAppContext, Tiling, px, size};

    #[test]
    fn the_bar_shows_where_the_os_draws_none() {
        assert!(!shows_bar(false, true) && !shows_bar(false, false));
        assert!(shows_bar(true, true), "Linux without server decorations");
        assert_eq!(shows_bar(true, false), cfg!(windows), "Windows hides its caption for the merged bar; elsewhere the OS draws one");
    }

    #[gpui_kit::test]
    fn the_frame_takes_nothing_of_the_size_asked_for(cx: &mut TestAppContext) {
        let asked = size(px(300.), px(200.));
        let (window, _) = testing::open(cx, asked, |_, cx| cx.new(|_| Empty));
        let grown = |cx: &mut TestAppContext| {
            cx.update_window(window, |_, window, _| {
                make_room(window);
                window.bounds().size - asked
            })
            .expect("open")
        };
        assert_eq!(grown(cx), size(px(0.), px(0.)), "the OS draws the frame outside the window");
        cx.simulate_window_decorations_change(window, Decorations::Client { tiling: Tiling::default() });
        let shadow = if cfg!(target_os = "linux") { 40. } else { 0. };
        assert_eq!(grown(cx), size(px(shadow + 2.), px(shadow + 36.)));
    }
}
