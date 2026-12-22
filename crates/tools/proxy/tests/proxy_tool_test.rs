mod common;

use std::cell::RefCell;
use std::rc::Rc;

use common::{act, bounds, click, has, shown, suite};
use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow `#[test]`.
use gpui_kit::{AnyView, AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, div, px, size};
use rustsuite_core::proxy::ProxyTool;
use rustsuite_proxy::history_panel::HistoryPanel;
use rustsuite_proxy::intercept_panel::InterceptPanel;
use rustsuite_proxy::match_replace_panel::MatchReplacePanel;
use rustsuite_proxy::proxy_tool::{self, TABS};
use rustsuite_proxy::web_sockets_panel::WebSocketsPanel;
use rustsuite_ui::settings_dialog;
use rustsuite_ui::testing;

struct Holder(Option<AnyView>);

impl Render for Holder {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.0.clone())
    }
}

const WHY: &str = "The proxy could not start: no CA. Resolve the problem and restart RustSuite.";

#[gpui_kit::test]
fn the_tabs_come_in_order_with_the_settings_panes(cx: &mut TestAppContext) {
    let (ctx, server) = suite();
    let tool = ProxyTool::new();
    let tabs = Rc::new(RefCell::new(Vec::new()));
    let (w, _) = {
        let (tabs, ctx, server) = (tabs.clone(), ctx.clone(), server.clone());
        testing::open(cx, size(px(1280.), px(800.)), move |window, cx| {
            *tabs.borrow_mut() = proxy_tool::tabs(&ctx, &tool, &server, window, cx);
            let first = tabs.borrow()[0].view.clone();
            cx.new(|_| Holder(Some(first)))
        })
    };
    cx.run_until_parked();
    let tabs = tabs.borrow();
    assert_eq!(tabs.iter().map(|t| t.title.to_string()).collect::<Vec<_>>(), TABS.to_vec());
    assert!(tabs[0].view.clone().downcast::<InterceptPanel>().is_ok());
    assert!(tabs[1].view.clone().downcast::<HistoryPanel>().is_ok());
    assert!(tabs[2].view.clone().downcast::<WebSocketsPanel>().is_ok());
    assert!(tabs[3].view.clone().downcast::<MatchReplacePanel>().is_ok());
    assert_eq!(tabs.iter().map(|t| t.launch.as_ref().map(|c| c.to_string())).collect::<Vec<_>>(), [None, None, None, None, Some("Proxy".to_string())]);

    act(cx, w, |window, cx| {
        assert!(has(window, cx, "Intercept off"), "{:?}", shown(window, cx));
        for category in ["Proxy", "Browser"] {
            let pane = settings_dialog::registered(category, cx).unwrap_or_else(|| panic!("{category} is registered"));
            let _ = pane(window, cx);
        }
    });
}

#[gpui_kit::test]
fn a_proxy_that_could_not_start_says_why(cx: &mut TestAppContext) {
    let tabs = Rc::new(RefCell::new(Vec::new()));
    let (w, holder) = {
        let tabs = tabs.clone();
        testing::open(cx, size(px(900.), px(500.)), move |_, cx| {
            *tabs.borrow_mut() = proxy_tool::failed(WHY.to_string(), cx);
            let view = tabs.borrow()[0].view.clone();
            cx.new(|_| Holder(Some(view)))
        })
    };
    cx.run_until_parked();
    assert_eq!(tabs.borrow().iter().map(|t| t.title.to_string()).collect::<Vec<_>>(), ["proxy"]);
    act(cx, w, |window, cx| assert!(shown(window, cx).iter().any(|t| t.contains("The proxy could not start: no CA.")), "{:?}", shown(window, cx)));

    act(cx, w, |window, cx| {
        let pane = settings_dialog::registered("Proxy", cx).expect("the pane is registered")(window, cx);
        holder.update(cx, |h, cx| {
            h.0 = Some(pane);
            cx.notify();
        });
    });
    act(cx, w, |window, cx| assert!(shown(window, cx).iter().any(|t| t.contains("Resolve the problem and restart RustSuite.")), "{:?}", shown(window, cx)));
}

#[gpui_kit::test]
fn the_out_of_scope_question_is_answered(cx: &mut TestAppContext) {
    let (w, _) = testing::open(cx, size(px(1000.), px(600.)), |_, cx| cx.new(|_| Holder(None)));
    let answers = Rc::new(RefCell::new(Vec::new()));
    let ask = |cx: &mut TestAppContext| {
        let answers = answers.clone();
        act(cx, w, move |window, cx| proxy_tool::out_of_scope_dialog(window, cx, move |stop, always, _, _| answers.borrow_mut().push((stop, always))));
    };

    ask(cx);
    act(cx, w, |window, cx| {
        for s in [ProxyTool::OUT_OF_SCOPE_TITLE, ProxyTool::OUT_OF_SCOPE_ALWAYS, "No", "Yes"] {
            assert!(has(window, cx, s), "{s:?} is missing from {:?}", shown(window, cx));
        }
        assert!(shown(window, cx).iter().any(|t| t.contains("You have added an item to the target scope.")), "{:?}", shown(window, cx));
        assert!(bounds(window, cx, "No")[0].origin.x < bounds(window, cx, "Yes")[0].origin.x, "Yes last");
        click(window, cx, "Yes", usize::MAX);
    });
    assert_eq!(*answers.borrow(), [(true, false)]);
    act(cx, w, |window, cx| assert!(!has(window, cx, ProxyTool::OUT_OF_SCOPE_TITLE), "closed"));

    ask(cx);
    act(cx, w, |window, cx| click(window, cx, ProxyTool::OUT_OF_SCOPE_ALWAYS, 0));
    act(cx, w, |window, cx| click(window, cx, "No", usize::MAX));
    assert_eq!(answers.borrow()[1], (false, true));

    // Closed without an answer: nothing is told.
    ask(cx);
    act(cx, w, |window, cx| window.press("escape", cx));
    assert_eq!(answers.borrow().len(), 2);
    act(cx, w, |window, cx| assert!(!has(window, cx, ProxyTool::OUT_OF_SCOPE_TITLE), "closed"));

    // Nothing to ask while no server records out-of-scope traffic.
    let tool = ProxyTool::new();
    act(cx, w, |window, cx| proxy_tool::ask_out_of_scope(&tool, window, cx));
    act(cx, w, |window, cx| assert!(!has(window, cx, ProxyTool::OUT_OF_SCOPE_TITLE)));
}

#[gpui_kit::test]
fn the_tool_is_the_proxy(_cx: &mut TestAppContext) {
    let (ctx, _) = suite();
    let ui = rustsuite_proxy::tool(&ctx);
    assert_eq!(ui.module().name(), "proxy");
    assert!(ui.always_tabbed());
    assert!(ui.menus().is_empty(), "no menu of its own");
}
