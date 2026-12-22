//! The About box: the logo, the build and what it runs on.

use gpui_kit::*;

use crate::ui::OptionDialog;

/// The panel (6 + 96 + 18 + 3 + 494 + 3 + 10) inside gpui-component's 16px dialog padding and 1px
/// border.
const WIDTH: f32 = 630.0 + 2.0 * 16.0 + 2.0;

pub fn show(window: &mut Window, cx: &mut App) {
    let rows: Vec<(&str, SharedString)> = vec![
        ("Build", rustsuite_core::core::VERSION.into()),
        ("Rust", Some(env!("RUSTSUITE_RUSTC")).filter(|v| !v.is_empty()).unwrap_or("-").into()),
        ("System", format!("{} ({})", sysinfo::System::long_os_version().unwrap_or_default(), std::env::consts::ARCH).into()),
        ("Licence", "GNU AGPL v3.0".into()),
    ];
    OptionDialog::new("About RustSuite").width(WIDTH).show(window, cx, move |_, _| body(&rows).into_any_element(), |_, _, _| {});
}

fn body(rows: &[(&str, SharedString)]) -> Div {
    // The columns as wide as their widest cell, so a long value wraps in its own.
    let table = div().grid().grid_cols_max_content(2).children(
        rows.iter().flat_map(|(k, v)| [div().pl(px(1.)).pr(px(18.2)).py(px(1.)).font_weight(FontWeight::BOLD).child(crate::ui::text(*k)), div().p(px(1.)).child(v.clone())]),
    );
    let logo = img("rustsuite/icons/rustsuite_256.png").flex_none().size(px(96.));
    div().flex().items_start().gap(px(18.)).pt(px(6.)).pl(px(6.)).pb(px(6.)).pr(px(10.)).child(logo).child(
        div()
            .w(px(500.))
            .p(px(3.))
            .flex()
            .flex_col()
            .text_size(px(12.))
            .line_height(px(15.))
            .child(div().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::BOLD).child("RustSuite"))
            .child(div().mt(px(15.)).child("An open-source web security testing suite built around an intercepting proxy."))
            .child(table),
    )
}
