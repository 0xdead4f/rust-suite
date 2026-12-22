//! The scope editor's advanced entry row as a user drives it.

use gpui_kit::test::{TestSupportExt, TestWindowExt};
use gpui_kit::{AnyWindowHandle, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, div, px, size};
use rustsuite_core::core::{ScopeRule, Settings, SuiteContext};
use rustsuite_ui::scope_editor::ScopeEditor;
use rustsuite_ui::testing;

struct Host(Entity<ScopeEditor>);

impl Render for Host {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().id("host").size_full().child(self.0.clone()).test_support()
    }
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
    })
    .expect("the window is open")
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) {
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        let at = gpui_kit::base::test_support::texts(window).iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("no text {text}")).bounds().center();
        window.click_at("host", at, cx);
    })
    .expect("the window is open");
}

#[gpui_kit::test]
fn removing_the_rule_being_edited_leaves_the_others_alone(cx: &mut TestAppContext) {
    Settings::in_memory().set_bool("test.scope.advanced", true);
    let ctx = SuiteContext::new();
    *ctx.scope().include_mut() = ["a", "b", "c"].map(|h| ScopeRule::new("any", h, "", "")).to_vec();
    let hosts = |ctx: &SuiteContext| ctx.scope().include().iter().map(|r| r.host.clone()).collect::<Vec<_>>();
    let shown = ctx.clone();
    let (window, _) = testing::open(cx, size(px(900.), px(500.)), |window, cx| {
        let editor = cx.new(|cx| ScopeEditor::with_key(&shown, shown.scope(), "test.scope.advanced", true, window, cx));
        cx.new(|_| Host(editor))
    });
    click(cx, window, "a");
    click(cx, window, "Edit");
    assert!(texts(cx, window).iter().any(|t| t == "Update"), "the rule is in the entry row");
    click(cx, window, "a");
    click(cx, window, "Remove");
    assert_eq!(hosts(&ctx), ["b", "c"]);
    click(cx, window, "Add");
    assert_eq!(hosts(&ctx), ["b", "c", "a"], "the edited rule is added, not written over b");
}
