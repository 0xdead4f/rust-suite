//! The window's own title bar, drawn when the menus merge into it.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_ui::glyphs::{Cap, Glyph, Join};
use rustsuite_ui::theme::{hex, palette};
use rustsuite_ui::ui::{self, UiFont as _};

use super::menus::Run;

pub const HEIGHT: f32 = 35.0;

/// The window's 1px outline while the title bar is drawn, in both themes.
pub const OUTLINE: u32 = 0x2B2B2B;

pub const CLOSE_HOVER: u32 = 0xE81123;

pub const WEST_PAD: f32 = 8.0;

/// Where the title goes and how wide it is drawn: centred on the window, it gives way to the menus
/// (`west` wide) and the buttons.
pub fn title_x(width: f32, west: f32, title: f32) -> (f32, f32) {
    let ew = 3.0 * HEIGHT;
    let room = (width - ew - west - 16.0).max(0.0);
    let tw = title.min(room);
    let x = (west + 8.0).max(((width - tw) / 2.0).floor().min(width - ew - 8.0 - tw));
    (x, tw)
}

/// Remembered between frames, so a drag that starts on the bar moves the window.
fn drag_state(window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state("title-bar-drag", cx, |_, _| false)
}

fn draggable(d: Stateful<Div>, moving: &Entity<bool>) -> Stateful<Div> {
    let d = d.window_control_area(WindowControlArea::Drag);
    // Windows moves, snaps and maximises the window from the hit test itself.
    if cfg!(windows) {
        return d;
    }
    let (down, up, out, mv) = (moving.clone(), moving.clone(), moving.clone(), moving.clone());
    d.on_mouse_down(MouseButton::Left, move |e, window, cx| {
        if e.click_count == 2 {
            down.update(cx, |m, _| *m = false);
            window.zoom_window();
        } else {
            down.update(cx, |m, _| *m = true);
        }
    })
    .on_mouse_up(MouseButton::Left, move |_, _, cx| up.update(cx, |m, _| *m = false))
    .on_mouse_down_out(move |_, _, cx| out.update(cx, |m, _| *m = false))
    .on_mouse_move(move |_, window, cx| {
        if *mv.read(cx) {
            mv.update(cx, |m, _| *m = false);
            window.start_window_move();
        }
    })
    .when(cfg!(target_os = "linux"), |d| d.on_mouse_down(MouseButton::Right, |e, window, _| window.show_window_menu(e.position)))
}

/// The buttons (0 minimise, 1 maximise, 2 close) left of the menus and at the right end: on Linux
/// as the desktop lays out (`layout`) and supports them, elsewhere all three at the right.
pub fn button_sides(layout: Option<WindowButtonLayout>, controls: WindowControls) -> (Vec<u8>, Vec<u8>) {
    let Some(layout) = layout else { return (Vec::new(), vec![0, 1, 2]) };
    let kinds = |side: [Option<WindowButton>; MAX_BUTTONS_PER_SIDE]| {
        side.into_iter()
            .flatten()
            .filter_map(|b| match b {
                WindowButton::Minimize => controls.minimize.then_some(0),
                WindowButton::Maximize => controls.maximize.then_some(1),
                WindowButton::Close => Some(2),
            })
            .collect()
    };
    (kinds(layout.left), kinds(layout.right))
}

/// `kind`: 0 minimise, 1 maximise, 2 close.
fn window_button(kind: u8, on_close: Run, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let p = palette();
    let id: &'static str = ["title-minimise", "title-maximise", "title-close"][kind as usize];
    let hovered = window.use_keyed_state(id, cx, |_, _| false);
    let over = *hovered.read(cx);
    let colour = if over && kind == 2 { gpui_kit::white() } else { p.text };
    let glyph = Glyph::new(&format!("window-button-{kind}"), HEIGHT, HEIGHT, colour, |g| {
        g.stroke(1.2, Cap::Square, Join::Miter);
        let (c, r) = (HEIGHT / 2.0, 4.5);
        match kind {
            0 => g.line(c - r, c, c + r, c),
            1 => g.rect(c - r + 0.5, c - r + 0.5, 2.0 * r - 1.0, 2.0 * r - 1.0, false),
            _ => g.line(c - r, c - r, c + r, c + r).line(c - r, c + r, c + r, c - r),
        };
    });
    let fill = if kind == 2 { hex(CLOSE_HOVER) } else { p.surface_2 };
    div()
        .id(id)
        .flex_none()
        .w(px(HEIGHT))
        .h(px(HEIGHT))
        .when(over, |d| d.bg(fill))
        .child(glyph)
        .map(|d| ui::tooltip(d, ["Minimise", "Maximise", "Close"][kind as usize]))
        .on_hover(move |h, _, cx| {
            hovered.update(cx, |v, cx| {
                if *v != *h {
                    *v = *h;
                    cx.notify();
                }
            })
        })
        .map(|d| {
            // Windows answers these itself: maximise toggles, with Snap Layouts on its button.
            if cfg!(windows) {
                d.window_control_area([WindowControlArea::Min, WindowControlArea::Max, WindowControlArea::Close][kind as usize])
            } else {
                d.on_click(move |_, window, cx| match kind {
                    0 => window.minimize_window(),
                    1 => window.zoom_window(),
                    _ => on_close(window, cx),
                })
            }
        })
        .test_support()
}

#[derive(IntoElement)]
pub struct TitleBar {
    pub title: SharedString,
    pub menus: AnyElement,
    pub menus_width: f32,
    pub width: f32,
    pub on_close: Run,
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let moving = drag_state(window, cx);
        #[cfg(target_os = "linux")]
        let layout = Some(cx.button_layout().unwrap_or_else(WindowButtonLayout::linux_default));
        #[cfg(not(target_os = "linux"))]
        let layout = None;
        let (left, right) = button_sides(layout, window.window_controls());
        let west = WEST_PAD + self.menus_width + left.len() as f32 * HEIGHT;
        let (x, tw) = title_x(self.width, west, ui::text_width(&self.title, ui::font_size(), false, cx));
        let mut button = |k: u8| window_button(k, self.on_close.clone(), window, cx).into_any_element();
        let (left, right): (Vec<_>, Vec<_>) = (left.into_iter().map(&mut button).collect(), right.into_iter().map(&mut button).collect());
        div()
            .id("title-bar")
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(px(HEIGHT))
            .bg(p.bg)
            .child(div().flex().flex_none().children(left))
            .child(draggable(div().id("title-west").flex_none().w(px(WEST_PAD)).h_full(), &moving))
            .child(div().flex_none().h_full().flex().items_center().child(self.menus))
            .child(draggable(div().id("title-drag").flex_1().h_full(), &moving))
            .child(div().flex().flex_none().children(right))
            .child(
                draggable(
                    div()
                        .id("title-text")
                        .absolute()
                        .top_0()
                        .left(px(x))
                        .w(px(tw))
                        .h_full()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .plain_font()
                        .text_color(p.text)
                        .whitespace_nowrap()
                        .child(ui::text(self.title.clone())),
                    &moving,
                )
                .test_support(),
            )
            .test_support()
    }
}

#[cfg(test)]
mod tests {
    use super::button_sides;
    use gpui_kit::{WindowButton, WindowButtonLayout, WindowControls};

    #[test]
    fn buttons_follow_the_desktop_layout() {
        let all = WindowControls { fullscreen: true, maximize: true, minimize: true, window_menu: true };
        assert_eq!(button_sides(None, all), (vec![], vec![0, 1, 2]), "off Linux: all three at the right");
        let gnome = WindowButtonLayout { left: [Some(WindowButton::Close), None, None], right: [Some(WindowButton::Minimize), Some(WindowButton::Maximize), None] };
        assert_eq!(button_sides(Some(gnome), all), (vec![2], vec![0, 1]));
        let tiling = WindowControls { maximize: false, minimize: false, ..all };
        assert_eq!(button_sides(Some(gnome), tiling), (vec![2], vec![]), "close always; the others where the desktop has them");
    }
}
