mod common;

use common::{act, bounds, click, click_at, double_click, has, left_of, redraws, shown, suite, type_into};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use rustsuite_core::proxy::MatchReplaceRule;
use rustsuite_proxy::match_replace_panel::{self, MatchReplacePanel};
use rustsuite_ui::testing;

#[gpui_kit::test]
fn the_tab_opens_with_the_shipped_rules(cx: &mut TestAppContext) {
    let (_ctx, server) = suite();
    let (w, _) = testing::open(cx, size(px(1280.), px(900.)), |window, cx| cx.new(|cx| MatchReplacePanel::new(&server, window, cx)));
    act(cx, w, |window, cx| {
        let t = shown(window, cx);
        for s in [
            "HTTP match and replace rules",
            "Use these settings to automatically replace parts of HTTP requests and responses passing through the Proxy.",
            "WebSocket match and replace rules",
            "Use these settings to automatically replace parts of WebSocket messages passing through the Proxy.",
            "Only apply to in-scope items",
            "Enabled",
            "Item",
            "Name",
            "Direction",
            "Comment",
            "Add",
            "Edit",
            "Remove",
            "Up",
            "Down",
        ] {
            assert!(t.iter().any(|x| x == s), "{s:?} is missing from {t:?}");
        }
        assert_eq!(bounds(window, cx, "Only apply to in-scope items").len(), 2, "one scope switch per section");
        // The first stock rule shows whole under the header.
        let header = bounds(window, cx, "Comment")[0];
        let first = bounds(window, cx, "Emulate IE");
        assert_eq!(first.len(), 1, "the first stock rule is shown: {t:?}");
        assert!(first[0].origin.y >= header.bottom(), "the first row {:?} starts under the header {header:?}", first[0]);
    });
    assert_eq!(server.match_replace.read().len(), MatchReplaceRule::defaults().len());
    assert!(server.ws_match_replace.read().is_empty(), "no WebSocket rules ship");
}

#[gpui_kit::test]
fn http_rules_are_added_edited_moved_and_removed_through_the_dialog(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let saved = ctx.change_stamp();
    server.match_replace.write().clear();
    let s = server.clone();
    let (w, rules) = testing::open(cx, size(px(1280.), px(700.)), move |window, cx| match_replace_panel::block(&s, false, window, cx));

    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Add match/replace rule"), "the dialog's title: {:?}", shown(window, cx));
        for s in ["Type:", "Name:", "Match:", "Replace:", "Comment:", "Regex match"] {
            assert!(has(window, cx, s), "{s:?} is missing");
        }
        type_into(window, cx, "rule-name", "agent");
        type_into(window, cx, "rule-match", "^User-Agent.*$");
        type_into(window, cx, "rule-replace", "User-Agent: test");
        type_into(window, cx, "rule-comment", "Mine");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert!(ctx.change_stamp() > saved, "autosave has something to write");
    {
        let r = server.match_replace.read();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0], {
            let mut x = MatchReplaceRule::new(true, MatchReplaceRule::REQ_HEADER, "^User-Agent.*$", "User-Agent: test", "Mine");
            x.name = "agent".into();
            x.literal = false;
            x
        });
    }

    act(cx, w, |window, cx| double_click(window, cx, "Mine"));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Edit match/replace rule"), "{:?}", shown(window, cx));
        click(window, cx, "Regex match", usize::MAX);
        type_into(window, cx, "rule-comment", "Literal now");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    {
        let r = server.match_replace.read();
        assert!(r[0].literal && r[0].enabled && r[0].comment == "Literal now", "{:?}", r[0]);
    }
    act(cx, w, |window, cx| assert!(has(window, cx, "Literal"), "the Type column says so"));

    act(cx, w, |window, cx| {
        let p = left_of(window, cx, "Request header", 40.);
        click_at(window, p, 1, cx);
    });
    assert!(!server.match_replace.read()[0].enabled, "the tick turned the rule off");

    // Down and Up keep the moved rule selected.
    server.match_replace.write().push(MatchReplaceRule::new(true, MatchReplaceRule::RESP_BODY, "a", "b", "Second"));
    act(cx, w, |window, cx| {
        click(window, cx, "Literal now", 0);
        click(window, cx, "Down", 0);
    });
    assert_eq!(server.match_replace.read()[1].comment, "Literal now");
    act(cx, w, |window, cx| click(window, cx, "Up", 0));
    assert_eq!(server.match_replace.read()[0].comment, "Literal now", "Up moved the same rule back");

    act(cx, w, |window, cx| click(window, cx, "Remove", 0));
    assert_eq!(server.match_replace.read().len(), 1);
    assert_eq!(server.match_replace.read()[0].comment, "Second");

    act(cx, w, |_, cx| rules.update(cx, |r, cx| r.restore_defaults(cx)));
    assert_eq!(*server.match_replace.read(), MatchReplaceRule::defaults());
}

#[gpui_kit::test]
fn websocket_rules_need_something_to_match(cx: &mut TestAppContext) {
    let (_ctx, server) = suite();
    let s = server.clone();
    let (w, rules) = testing::open(cx, size(px(1280.), px(700.)), move |window, cx| match_replace_panel::block(&s, true, window, cx));

    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Add WebSocket match/replace rule"), "{:?}", shown(window, cx));
        assert!(has(window, cx, "Direction:") && !has(window, cx, "Name:"), "no name for a WebSocket rule");
        type_into(window, cx, "rule-replace", "pong");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert!(server.ws_match_replace.read().is_empty(), "a rule with a blank match is dropped");

    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| type_into(window, cx, "rule-match", "ping"));
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    {
        let r = server.ws_match_replace.read();
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].kind.as_str(), r[0].r#match.as_str(), r[0].enabled, r[0].literal), (MatchReplaceRule::WS_BOTH, "ping", true, false));
    }

    act(cx, w, |window, cx| click(window, cx, "Only apply to in-scope items", 0));
    assert!(server.options.read().ws_match_replace_in_scope_only);
    assert!(!server.options.read().match_replace_in_scope_only, "only the WebSocket switch");

    // Added from outside the table, as the agent does.
    server.ws_match_replace.write().push(MatchReplaceRule::new(true, MatchReplaceRule::WS_BOTH, "heartbeat", "", ""));
    assert!(redraws(cx, &rules, || server.settings_edited()));
    act(cx, w, |window, cx| assert!(has(window, cx, "heartbeat"), "{:?}", shown(window, cx)));

    act(cx, w, |_, cx| rules.update(cx, |r, cx| r.restore_defaults(cx)));
    assert!(server.ws_match_replace.read().is_empty());
}
