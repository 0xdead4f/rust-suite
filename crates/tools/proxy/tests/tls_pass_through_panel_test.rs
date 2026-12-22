//! One test: the settings keys are shared by the process.

mod common;

use common::{act, bounds, click, click_at, has, shown, suite, type_into};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext as _, ClipboardItem, InputEvent as _, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, TestAppContext, px, size};
use rustsuite_core::proxy::TlsPassThrough;
use rustsuite_proxy::tls_pass_through_panel::TlsPassThroughPanel;
use rustsuite_ui::testing;

const PROMPT: &str = "Host, with an optional port (for example *.example.com or api.example.com:8443):";
const AUTO: &str = "Automatically add entries on client TLS negotiation failure";

#[gpui_kit::test]
fn entries_are_added_edited_pasted_and_removed(cx: &mut TestAppContext) {
    let (ctx, _server) = suite();
    let s = ctx.settings().clone();
    TlsPassThrough::set_entries(&s, &[]);
    s.remove(TlsPassThrough::AUTO_ADD_KEY);
    let entries = || TlsPassThrough::entries(&s);
    let c = ctx.clone();
    let (w, _) = testing::open(cx, size(px(1280.), px(700.)), move |window, cx| cx.new(|cx| TlsPassThroughPanel::new(&c, window, cx)));
    act(cx, w, |window, cx| {
        for t in ["Host / port", "Add", "Edit", "Remove", "Paste", AUTO] {
            assert!(has(window, cx, t), "{t:?} is missing from {:?}", shown(window, cx));
        }
    });

    // A URL is cut down to its host and port.
    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Add TLS pass-through target") && has(window, cx, PROMPT), "{:?}", shown(window, cx));
        type_into(window, cx, "tls-target", "https://api.example.com:8443/login");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(entries(), ["api.example.com:8443"]);
    act(cx, w, |window, cx| assert!(has(window, cx, "api.example.com:8443")));

    act(cx, w, |window, cx| {
        click(window, cx, "api.example.com:8443", 0);
        click(window, cx, "Edit", 0);
    });
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Edit TLS pass-through target"), "{:?}", shown(window, cx));
        assert_eq!(window.find("tls-target").value(), Some("api.example.com:8443"));
        type_into(window, cx, "tls-target", "*.example.com");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(entries(), ["*.example.com"]);

    // Edit with nothing selected adds; a blank answer adds nothing.
    act(cx, w, |window, cx| click(window, cx, "Edit", 0));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Add TLS pass-through target"), "nothing is selected after a change");
        type_into(window, cx, "tls-target", "   ");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(entries(), ["*.example.com"]);

    // One entry per line; an entry already there is not added again.
    cx.write_to_clipboard(ClipboardItem::new_string("a.example.org\r\nb.example.org\r*.EXAMPLE.com\n".into()));
    act(cx, w, |window, cx| click(window, cx, "Paste", 0));
    assert_eq!(entries(), ["*.example.com", "a.example.org", "b.example.org"]);

    // A shift-click extends the selection.
    act(cx, w, |window, cx| {
        click(window, cx, "a.example.org", 0);
        let p = bounds(window, cx, "b.example.org")[0].center();
        let modifiers = Modifiers { shift: true, ..Modifiers::default() };
        window.dispatch_event(MouseDownEvent { button: MouseButton::Left, position: p, modifiers, click_count: 1, first_mouse: false }.to_platform_input(), cx);
        window.dispatch_event(MouseUpEvent { button: MouseButton::Left, position: p, modifiers, click_count: 1 }.to_platform_input(), cx);
    });
    act(cx, w, |window, cx| click(window, cx, "Remove", 0));
    assert_eq!(entries(), ["*.example.com"]);

    // A change made elsewhere shows at once.
    TlsPassThrough::add(&s, "c.example.net");
    act(cx, w, |_, _| {});
    act(cx, w, |window, cx| assert!(has(window, cx, "c.example.net"), "{:?}", shown(window, cx)));

    act(cx, w, |window, cx| click(window, cx, AUTO, 0));
    assert!(TlsPassThrough::auto_add(&s));
    s.set_bool(TlsPassThrough::AUTO_ADD_KEY, false);
    act(cx, w, |_, _| {});
    act(cx, w, |window, cx| {
        let b = bounds(window, cx, AUTO)[0];
        click_at(window, b.center(), 1, cx);
    });
    assert!(TlsPassThrough::auto_add(&s), "the box showed the setting turned off, so the click turned it on");
}
