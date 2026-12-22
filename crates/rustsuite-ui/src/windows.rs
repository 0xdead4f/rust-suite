//! A tool's own top-level windows: titled, sized, with the suite's icon, centred on their owner.

use gpui_kit::*;
use rustsuite_core::core::{Os, Settings};

use crate::{app_icon, client_frame, shell};

pub use crate::client_frame::on_close;

/// The Wayland app_id and X11 WM_CLASS, which the desktop file's `StartupWMClass` names.
pub const APP_ID: &str = "rustsuite";

pub const MERGE_TITLE_BAR: &str = "ui.mergeTitleBar";

/// Whether the main menus merge into the title bar.
pub fn merged(settings: &Settings) -> bool {
    settings.get_bool(MERGE_TITLE_BAR, !Os::MAC)
}

/// For a window that merges its title bar with the main window's: on Windows the frame draws it.
pub fn merge_title_bar(options: &mut WindowOptions, settings: &Settings) {
    if cfg!(windows)
        && merged(settings)
        && let Some(t) = &mut options.titlebar
    {
        t.appears_transparent = true;
    }
}

/// Placed by `near`, or by the main window. From one of the main window's own handlers pass that
/// window: while it is being updated it cannot say where it is.
pub fn open<V: Render>(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    near: Option<&Window>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V>,
) -> Result<(AnyWindowHandle, Entity<V>)> {
    open_window(options(title, size, near, cx), cx, build)
}

/// [`gpui_kit::open_window`] for every window but the main one: it gives the frame the title.
pub fn open_window<V: Render>(options: WindowOptions, cx: &mut App, build: impl FnOnce(&mut Window, &mut App) -> Entity<V>) -> Result<(AnyWindowHandle, Entity<V>)> {
    let (title, merged) = options.titlebar.as_ref().map_or((SharedString::default(), false), |t| (t.title.clone().unwrap_or_default(), t.appears_transparent));
    let opened = gpui_kit::open_window(options, cx, build)?;
    let _ = opened.0.update(cx, |_, window, cx| {
        client_frame::set_title(window, &title, cx);
        if cfg!(target_os = "linux") || merged {
            client_frame::show_bar(window, cx);
        }
        client_frame::make_room(window);
    });
    Ok(opened)
}

/// The options [`open`] uses, for a caller that sets more of them.
pub fn options(title: impl Into<SharedString>, size: Size<Pixels>, near: Option<&Window>, cx: &mut App) -> WindowOptions {
    let owner = match near {
        Some(w) => Some((w.bounds(), w.display(cx))),
        None => shell::main_window(cx).and_then(|h| h.update(cx, |_, w, cx| (w.bounds(), w.display(cx))).ok()),
    };
    let (bounds, display_id) = match owner {
        Some((owner, Some(display))) => (Bounds::new(relative_to(owner, display.bounds(), size), size), Some(display.id())),
        _ => {
            let display_id = cx.active_display().map(|d| d.id());
            (Bounds::centered(display_id, size, cx), display_id)
        }
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
        icon: app_icon::window_icon(),
        display_id,
        app_id: Some(APP_ID.into()),
        ..Default::default()
    }
}

/// Centred on `owner`; when that runs off the bottom of `screen`, put beside the owner on the side
/// with more room; then kept on `screen`, the top and left edges winning.
fn relative_to(owner: Bounds<Pixels>, screen: Bounds<Pixels>, size: Size<Pixels>) -> Point<Pixels> {
    let i = |p: Pixels| p.as_f32() as i32;
    let (ox, oy, ow, oh) = (i(owner.origin.x), i(owner.origin.y), i(owner.size.width), i(owner.size.height));
    let (sx, sy, sw, sh) = (i(screen.origin.x), i(screen.origin.y), i(screen.size.width), i(screen.size.height));
    let (w, h) = (i(size.width), i(size.height));
    let (mut x, mut y) = (ox + (ow - w) / 2, oy + (oh - h) / 2);
    if y + h > sy + sh {
        y = sy + sh - h;
        x = if ox - sx + ow / 2 < sw / 2 { ox + ow } else { ox - w };
    }
    let x = x.min(sx + sw - w).max(sx);
    let y = y.min(sy + sh - h).max(sy);
    point(px(x as f32), px(y as f32))
}

#[cfg(test)]
mod tests {
    use super::{MERGE_TITLE_BAR, merge_title_bar, options, relative_to};
    use gpui_kit::{Bounds, TestAppContext, point, px, size};
    use rustsuite_core::core::Settings;

    #[gpui_kit::test]
    fn windows_name_the_desktop_file_and_merge_where_asked(cx: &mut TestAppContext) {
        let mut o = cx.update(|cx| options("Settings", size(px(900.), px(600.)), None, cx));
        assert_eq!(o.app_id.as_deref(), Some("rustsuite"));
        let settings = Settings::in_memory();
        settings.set_bool(MERGE_TITLE_BAR, true);
        merge_title_bar(&mut o, &settings);
        assert_eq!(o.titlebar.as_ref().map(|t| t.appears_transparent), Some(cfg!(windows)), "only Windows hides its caption for the frame's bar");
        let mut o = cx.update(|cx| options("Settings", size(px(900.), px(600.)), None, cx));
        settings.set_bool(MERGE_TITLE_BAR, false);
        merge_title_bar(&mut o, &settings);
        assert_eq!(o.titlebar.map(|t| t.appears_transparent), Some(false));
    }

    fn at(x: f32, y: f32, w: f32, h: f32) -> Bounds<gpui_kit::Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn places_as_set_location_relative_to() {
        let screen = at(0., 0., 1920., 1080.);
        // Centred on the owner.
        assert_eq!(relative_to(at(100., 100., 1000., 800.), screen, size(px(820.), px(560.))), point(px(190.), px(220.)));
        // Off the bottom: at the screen's foot, right of an owner in the left half...
        assert_eq!(relative_to(at(0., 600., 800., 400.), screen, size(px(400.), px(600.))), point(px(800.), px(480.)));
        // ...left of one in the right half.
        assert_eq!(relative_to(at(1200., 600., 600., 400.), screen, size(px(400.), px(600.))), point(px(800.), px(480.)));
        // Bigger than the screen: the top left corner stays on it.
        assert_eq!(relative_to(screen, screen, size(px(2000.), px(1200.))), point(px(0.), px(0.)));
        // Odd sizes truncate.
        assert_eq!(relative_to(at(0., 0., 101., 101.), screen, size(px(50.), px(50.))), point(px(25.), px(25.)));
    }
}
