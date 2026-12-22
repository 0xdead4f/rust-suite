//! Headless UI tests: [`open`] shows a view in a test window, and `gpui_kit::test::TestWindowExt`
//! finds elements by id (a plain `div` also needs `.test_support()`). Import gpui-kit's names one
//! by one: the `test` of `gpui_kit::*` shadows the built-in `#[test]` that `#[gpui_kit::test]`
//! emits ("recursion limit reached").

use gpui_kit::*;

struct Ready;

impl Global for Ready {}

pub fn open<V: Render>(cx: &mut TestAppContext, size: Size<Pixels>, build: impl FnOnce(&mut Window, &mut App) -> Entity<V>) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        if !cx.has_global::<Ready>() {
            crate::init(cx);
            cx.set_global(Ready);
        }
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size })), ..Default::default() };
        gpui_kit::open_window(options, cx, build).expect("open a test window")
    })
}
