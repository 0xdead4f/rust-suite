use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyWindowHandle, AppContext, Entity, TestAppContext, point, px, size};
use rustsuite_core::core::{NetworkConfig, Settings, SuiteContext};
use rustsuite_intruder::OptionsPanel;
use rustsuite_ui::testing;

fn open(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<OptionsPanel>) {
    testing::open(cx, size(px(700.), px(4000.)), |window, cx| cx.new(|cx| OptionsPanel::new(window, cx)))
}

fn texts(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App) -> Vec<String> {
    window.render_frame(cx);
    gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
}

fn click_text(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, text: &str) {
    window.render_frame(cx);
    let t = gpui_kit::base::test_support::texts(window).into_iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("no text {text:?}"));
    let b = t.bounds();
    let at = point(b.origin.x + b.size.width / 2., b.origin.y + b.size.height / 2.);
    window.drag(at, at, cx);
}

#[gpui_kit::test]
fn a_new_attack_has_the_reference_defaults(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let p = view.read(cx);
        let o = p.engine_options();
        assert!(o.update_content_length && o.set_connection_header);
        assert_eq!((o.retries, o.retry_pause_ms), (3, 2000));
        assert!(o.store_requests && o.store_responses && o.baseline_request);
        assert!(!(o.dos_mode || o.auto_pause || o.store_full_payloads || o.save_to_project));
        assert_eq!(o.redirects, "never");
        assert!(!p.follow_redirects() && !o.cookies_in_redirects);
        assert_eq!(o.keep_alive, Some(true));
        assert!(o.pause_expressions.is_empty() && !o.pause_regex && !o.pause_case_sensitive);
        let grep = p.grep_expressions();
        for e in ["error", "exception", "SQL", "ORA-", "not found", "stack"] {
            assert!(grep.iter().any(|g| g == e), "{e} in {grep:?}");
        }
        assert!(grep.len() >= 15);
        assert_eq!(p.response_grep().column_count(), 0, "no grep columns until asked");
        assert!(p.prefers_http2(None), "HTTP/2 with no project");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_http2_preference_is_the_projects_unless_overridden(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = ctx.settings();
    cx.update_window(window, |_, window, cx| {
        s.set_bool(NetworkConfig::HTTP2_DEFAULT, false);
        assert!(!view.read(cx).prefers_http2(Some(s)));
        s.set_bool(NetworkConfig::HTTP2_DEFAULT, true);
        assert!(view.read(cx).prefers_http2(Some(s)));
        click_text(window, cx, "Override the project-level HTTP/2 setting");
        click_text(window, cx, "Default to HTTP/2 if the server supports it");
        assert!(!view.read(cx).prefers_http2(Some(s)));
    })
    .unwrap();
}

#[gpui_kit::test]
fn every_section_is_there_in_order(cx: &mut TestAppContext) {
    let (window, _) = open(cx);
    cx.update_window(window, |_, window, cx| {
        let shown = texts(window, cx);
        let titles = [
            "Save attack",
            "Request headers",
            "Error handling",
            "Attack results",
            "Auto-pause attack",
            "Grep - Match",
            "Grep - Extract",
            "Grep - Payloads",
            "Redirections",
            "HTTP/1 connection reuse",
            "HTTP version",
        ];
        let at: Vec<usize> = titles.iter().map(|t| shown.iter().position(|s| s == t).unwrap_or_else(|| panic!("{t} in {shown:?}"))).collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]), "in order: {at:?}");
    })
    .unwrap();
}

#[gpui_kit::test]
fn the_controls_change_the_settings_and_a_configuration_puts_them_back(cx: &mut TestAppContext) {
    let (window, view) = open(cx);
    cx.update_window(window, |_, window, cx| {
        click_text(window, cx, "Store full payloads");
        click_text(window, cx, "Always");
        assert!(view.read(cx).engine_options().store_full_payloads);
        assert_eq!(view.read(cx).engine_options().redirects, "always");
        assert!(view.read(cx).follow_redirects());
        let taken = view.read(cx).capture();
        assert_eq!(taken["fullPayloads"], "true");
        view.update(cx, |v, cx| {
            let mut m = taken.clone();
            m.insert("follow".into(), "0".into());
            v.apply(&m, window, cx);
        });
        assert_eq!(view.read(cx).engine_options().redirects, "never");
        assert!(view.read(cx).engine_options().store_full_payloads);
    })
    .unwrap();
}
