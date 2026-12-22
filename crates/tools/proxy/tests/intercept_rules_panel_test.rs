mod common;

use std::sync::Arc;

use common::{act, bounds, click, click_at, double_click, free_port, has, left_of, shown, suite, type_into};
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Point, TestAppContext, px, size};
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::{ProxyListener, ProxyRule, ProxyServer};
use rustsuite_proxy::intercept_rules_panel::InterceptRulesPanel;
use rustsuite_ui::settings::settings_page as sp;
use rustsuite_ui::testing;

const REQUESTS: &str = "Intercept requests based on the following rules:";
const RESPONSES: &str = "Intercept responses based on the following rules:";
const MASTER_OFF: &str = "Master interception is turned off";

fn open(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, response: bool) -> AnyWindowHandle {
    let (ctx, server) = (ctx.clone(), server.clone());
    let (key, text) = if response { ("proxy.opt.interceptResponses", RESPONSES) } else { ("proxy.opt.interceptRequests", REQUESTS) };
    testing::open(cx, size(px(1280.), px(700.)), move |window, cx| {
        cx.new(|cx| {
            let on = sp::check(ctx.settings(), key, !response, text, cx);
            InterceptRulesPanel::new(&server, response, on, window, cx)
        })
    })
    .0
}

/// Presses the chooser on the form row labelled `label`, then the keys, then Enter.
fn choose(window: &mut gpui_kit::Window, cx: &mut gpui_kit::App, label: &str, keys: &[&str]) {
    // The choosers start where the widest label ends.
    let x = bounds(window, cx, "Boolean operator:")[0].right() + px(25.);
    let y = bounds(window, cx, label)[0].center().y;
    click_at(window, Point { x, y }, 1, cx);
    for k in keys.iter().chain(&["enter"]) {
        window.press(k, cx);
    }
}

#[gpui_kit::test]
fn the_chains_open_as_shipped(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let w = open(cx, &ctx, &server, false);
    act(cx, w, |window, cx| {
        let t = shown(window, cx);
        for s in [
            REQUESTS,
            MASTER_OFF,
            "Enabled",
            "Operator",
            "Match type",
            "Relationship",
            "Condition",
            "Add",
            "Edit",
            "Remove",
            "Up",
            "Down",
            "File extension",
            "Does not match",
            "(^gif$|^jpg$|^png$|^css$|^js$|^ico$|^svg$|^eot$|^woff$|^woff2$|^ttf$)",
            "Contains parameters",
            "HTTP method",
            "(get|post)",
            "URL",
            "Is in target scope",
        ] {
            assert!(t.iter().any(|x| x == s), "{s:?} is missing from {t:?}");
        }
        // The first rule starts the chain, so it shows no operator.
        assert_eq!((bounds(window, cx, "Or").len(), bounds(window, cx, "And").len()), (2, 1), "{t:?}");
    });

    // The note goes once interception is on and the listeners next change.
    server.options.write().intercepting_enabled = true;
    server.stop(&mut ProxyListener::new(free_port()));
    cx.run_until_parked();
    act(cx, w, |window, cx| assert!(!has(window, cx, MASTER_OFF)));

    let w = open(cx, &ctx, &server, true);
    act(cx, w, |window, cx| {
        for s in [RESPONSES, "Content type", "Matches", "text", "Was modified", "Was intercepted", "Response code", "^304$"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        assert!(!has(window, cx, MASTER_OFF), "interception is on");
    });
}

#[gpui_kit::test]
fn rules_are_added_edited_ticked_moved_and_removed(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    server.request_rules.write().clear();
    let w = open(cx, &ctx, &server, false);
    let saved = ctx.change_stamp();
    let rules = || server.request_rules.read().clone();

    // A first rule is stored with "or", its condition trimmed.
    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| {
        for s in ["Add interception rule", "Boolean operator:", "Match type:", "Relationship:", "Condition:"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        type_into(window, cx, "rule-condition", "  example  ");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(rules(), vec![ProxyRule::new(true, "or", "URL", "matches", "example")]);
    assert!(ctx.change_stamp() > saved, "autosave has something to write");

    // Choosing what the rule looks at resets how it compares; a match type that compares against nothing
    // greys and empties the condition.
    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| type_into(window, cx, "rule-condition", "dropped"));
    act(cx, w, |window, cx| choose(window, cx, "Match type:", &["up", "up"]));
    act(cx, w, |window, cx| {
        assert_eq!(window.find("rule-condition").value(), Some(""), "emptied");
        type_into(window, cx, "rule-condition", "typed");
        assert_eq!(window.find("rule-condition").value(), Some(""), "greyed: the protocol takes no condition");
    });
    act(cx, w, |window, cx| choose(window, cx, "Boolean operator:", &["up"]));
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(rules()[1], ProxyRule::new(true, "and", "protocol", "is http", ""));
    act(cx, w, |window, cx| assert!(has(window, cx, "Protocol") && has(window, cx, "Is http") && has(window, cx, "And")));

    act(cx, w, |window, cx| click(window, cx, "Add", 0));
    act(cx, w, |window, cx| choose(window, cx, "Match type:", &["up", "up"]));
    act(cx, w, |window, cx| choose(window, cx, "Match type:", &["down"]));
    act(cx, w, |window, cx| type_into(window, cx, "rule-condition", "POST"));
    act(cx, w, |window, _| assert_eq!(window.find("rule-condition").value(), Some("POST"), "HTTP method takes a condition"));
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(rules()[2], ProxyRule::new(true, "or", "HTTP method", "matches", "POST"));

    // Editing the first rule keeps whether it is enabled.
    server.request_rules.write()[0].enabled = false;
    act(cx, w, |window, cx| double_click(window, cx, "example"));
    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Edit interception rule"), "{:?}", shown(window, cx));
        assert_eq!(window.find("rule-condition").value(), Some("example"));
        type_into(window, cx, "rule-condition", "changed");
    });
    act(cx, w, |window, cx| click(window, cx, "OK", usize::MAX));
    assert_eq!(rules()[0], ProxyRule::new(false, "or", "URL", "matches", "changed"));

    act(cx, w, |window, cx| {
        let p = left_of(window, cx, "And", 35.);
        click_at(window, p, 1, cx);
    });
    assert!(!rules()[1].enabled, "the tick turned the protocol rule off");

    act(cx, w, |window, cx| {
        click(window, cx, "POST", 0);
        click(window, cx, "Up", 0);
    });
    assert_eq!(rules().iter().map(|r| r.match_item.as_str()).collect::<Vec<_>>(), ["URL", "HTTP method", "protocol"]);
    act(cx, w, |window, cx| click(window, cx, "Up", 0));
    assert_eq!(rules()[0].match_item, "HTTP method", "first now");
    act(cx, w, |window, cx| click(window, cx, "Up", 0));
    assert_eq!(rules()[0].match_item, "HTTP method", "nowhere further up");
    act(cx, w, |window, cx| click(window, cx, "Down", 0));
    assert_eq!(rules()[1].match_item, "HTTP method");

    act(cx, w, |window, cx| click(window, cx, "Remove", 0));
    assert_eq!(rules().iter().map(|r| r.match_item.as_str()).collect::<Vec<_>>(), ["URL", "protocol"]);
    act(cx, w, |window, cx| click(window, cx, "Remove", 0));
    assert_eq!(rules().len(), 2, "no selection, nothing removed");
}
