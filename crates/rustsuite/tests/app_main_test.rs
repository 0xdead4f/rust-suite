//! The app's start, over stand-in tools.

use std::path::PathBuf;
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
// Not `gpui_kit::*`: its `test` would shadow the built-in `#[test]`.
use gpui_kit::{AnyWindowHandle, App, AppContext, Context, IntoElement, Render, Styled, TestAppContext, Window, div, px, size};
use rustsuite::app;
use rustsuite::bootstrap::{self, Registered};
use rustsuite::project::project_startup_dialog::WELCOME;
use rustsuite_core::core::{ScopeRule, Settings, SuiteContext, ToolModule};
use rustsuite_core::ui::Main;
use rustsuite_ui::theme::{self, ThemeChoice};
use rustsuite_ui::{Tab, ToolUi, shell, testing};

/// A scratch HOME for the whole run: the recent projects and the logs are never written to the
/// user's.
fn home() -> PathBuf {
    static ONCE: Once = Once::new();
    let home = std::env::temp_dir().join(format!("rustsuite-app-main-test-{}", std::process::id()));
    ONCE.call_once(|| {
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("make the home");
        // SAFETY: every test calls this first, so no other thread reads the environment yet.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("USERPROFILE", &home);
        }
        assert_eq!(Main::home(), home.join(".rustsuite"));
    });
    home
}

fn session() -> Arc<SuiteContext> {
    home();
    let _ = Settings::in_memory();
    SuiteContext::new()
}

#[test]
fn the_tools_take_bootstraps_order() {
    let ctx = session();
    let registered = bootstrap::register_tools(&ctx);
    let names: Vec<String> = registered.tools.iter().map(|t| t.module().name()).collect();
    assert_eq!(names, ["agent", "target", "proxy", "intruder", "repeater", "scanner", "issue"]);
    assert!((registered.proxy_server)().is_none(), "no proxy server before the proxy tool starts");
}

struct Module(&'static str);

impl ToolModule for Module {
    fn name(&self) -> String {
        self.0.to_string()
    }
}

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

struct Fake(Arc<dyn ToolModule>);

impl ToolUi for Fake {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.0.clone()
    }

    fn tabs(&mut self, _: &mut Window, cx: &mut App) -> Vec<Tab> {
        vec![Tab::new(self.0.name(), cx.new(|_| Blank))]
    }
}

fn registered() -> Registered {
    let tools = ["target", "proxy", "repeater"].into_iter().map(|n| Box::new(Fake(Arc::new(Module(n)))) as Box<dyn ToolUi>).collect();
    Registered { tools, proxy_server: Arc::new(|| None) }
}

fn ui(cx: &mut TestAppContext) {
    testing::open(cx, size(px(200.), px(100.)), |_, cx| cx.new(|_| Blank));
    cx.update(rustsuite::project::init);
}

fn start(cx: &mut TestAppContext, ctx: &Arc<SuiteContext>, project: Option<PathBuf>) -> Vec<AnyWindowHandle> {
    let before = cx.windows();
    let r = registered();
    cx.update(|cx| app::start(ctx, r, project, cx));
    cx.run_until_parked();
    cx.windows().into_iter().filter(|w| !before.contains(w)).collect()
}

fn texts(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        gpui_kit::base::test_support::texts(window).iter().map(|t| t.text().to_string()).collect()
    })
    .expect("the window is open")
}

fn click(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("click");
    cx.run_until_parked();
}

fn main_window(cx: &mut TestAppContext) -> Option<AnyWindowHandle> {
    cx.update(|cx| shell::main_window(cx))
}

fn said_started(ctx: &SuiteContext) -> bool {
    let line = format!("RustSuite {} started", Main::VERSION);
    ctx.alerts().iter().any(|a| a.message == line)
}

/// Let the suite's own threads finish, up to five seconds.
fn wait_until(cx: &mut TestAppContext, mut done: impl FnMut(&mut TestAppContext) -> bool) {
    let start = Instant::now();
    while !done(cx) {
        assert!(start.elapsed() < Duration::from_secs(5), "timed out");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

#[gpui_kit::test]
fn without_a_project_the_startup_dialog_comes_first(cx: &mut TestAppContext) {
    let ctx = session();
    ui(cx);
    let opened = start(cx, &ctx, None);
    assert_eq!(opened.len(), 1, "only the startup dialog");
    assert!(texts(cx, opened[0]).iter().any(|t| t == WELCOME), "the startup dialog");
    assert!(main_window(cx).is_none(), "no main window yet");
    assert!(ctx.tools().is_empty(), "the tools are not entered before the main window");
}

#[gpui_kit::test]
fn cancel_opens_no_main_window(cx: &mut TestAppContext) {
    let ctx = session();
    ui(cx);
    let dialog = start(cx, &ctx, None)[0];
    click(cx, dialog, "startup-cancel");
    assert!(cx.update_window(dialog, |_, _, _| ()).is_err(), "the dialog has gone");
    assert!(main_window(cx).is_none(), "no main window");
    assert!(!said_started(&ctx));
}

#[gpui_kit::test]
fn next_opens_the_main_window_and_says_the_suite_started(cx: &mut TestAppContext) {
    let ctx = session();
    ui(cx);
    let dialog = start(cx, &ctx, None)[0];
    click(cx, dialog, "startup-next");
    assert!(cx.update_window(dialog, |_, _, _| ()).is_err(), "the dialog has gone");
    let main = main_window(cx).expect("the main window");
    assert!(said_started(&ctx));
    let names: Vec<String> = ctx.tools().iter().map(|t| t.name()).collect();
    assert_eq!(names, ["target", "proxy", "repeater"], "the tools entered in their order");
    let drawn = texts(cx, main);
    for tab in ["Target", "Proxy", "Repeater"] {
        assert!(drawn.iter().any(|t| t == tab), "the {tab} tab: {drawn:?}");
    }
    assert_eq!(ctx.project_file(), None, "a temporary project");
}

#[gpui_kit::test]
fn a_project_on_the_command_line_skips_the_dialog(cx: &mut TestAppContext) {
    let ctx = session();
    ui(cx);
    let file = home().join("from-the-command-line.rsuite");
    let _ = std::fs::remove_file(&file);
    let opened = start(cx, &ctx, Some(file.clone()));
    let main = main_window(cx).expect("the main window at once");
    assert_eq!(opened, [main], "no startup dialog");
    wait_until(cx, |_| ctx.project_file().as_deref() == Some(file.as_path()));
    assert!(file.exists());
    assert!(ctx.alerts().iter().any(|a| a.message == "New project: from-the-command-line.rsuite"));
    assert!(!said_started(&ctx), "Java said the suite started only when the dialog was left");
}

#[gpui_kit::test]
fn a_theme_that_cannot_be_used_is_reported(cx: &mut TestAppContext) {
    let ctx = session();
    ThemeChoice::Custom("No Such Theme".into()).save();
    ui(cx);
    let why = theme::problem().expect("the theme is missing");
    start(cx, &ctx, Some(home().join("theme.rsuite")));
    let main = main_window(cx).expect("the main window");
    let drawn = texts(cx, main);
    ThemeChoice::Light.save();
    assert!(why.contains("No Such Theme") && drawn.contains(&why), "{why} in {drawn:?}");
    assert!(ctx.alerts().iter().any(|a| a.message == why), "and in the event log");
}

#[gpui_kit::test]
fn a_command_line_project_that_cannot_be_created_is_reported(cx: &mut TestAppContext) {
    let ctx = session();
    ui(cx);
    start(cx, &ctx, Some(home().join("no-such-folder").join("x.rsuite")));
    let main = main_window(cx).expect("the main window");
    wait_until(cx, |cx| texts(cx, main).iter().any(|t| t.starts_with("Could not create the project file:")));
    assert_eq!(ctx.project_file(), None);
}

#[gpui_kit::test]
fn an_edited_scope_is_saved_with_no_settings_page_open(cx: &mut TestAppContext) {
    let ctx = session();
    ui(cx);
    start(cx, &ctx, Some(home().join("scope.rsuite")));
    ctx.drop_scope().include_mut().push(ScopeRule::prefix("example.com", false).expect("a rule"));
    ctx.scope_changed();
    assert_ne!(ctx.settings().get(SuiteContext::DROP_CUSTOM, ""), "");
    ctx.settings().remove(SuiteContext::DROP_CUSTOM);
}
