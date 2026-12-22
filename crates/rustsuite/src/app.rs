//! The start on the UI thread, the main window, and what the suite closes as it quits.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::agent::mcp_client;
use rustsuite_core::core::{Debug, SuiteContext};
use rustsuite_core::ui::{Main, RecentProjects, Restart, UiScale};
use rustsuite_ui::theme;
use rustsuite_ui::ui::{self, DialogKind};

use crate::bootstrap::{self, Registered};
use crate::frame;
use crate::project::project_startup_dialog::{self, ProjectStartupDialog};
use crate::project::startup;
use crate::project::state_io::panic_text;
use crate::settings;

pub fn run() {
    // The start window closes before the main one opens; off macOS, GPUI would quit in between.
    gpui_kit::application().with_assets(rustsuite_ui::Assets).with_quit_mode(QuitMode::Explicit).run(|cx| {
        rustsuite_ui::init(cx);
        crate::project::init(cx);
        // Quitting through GPUI runs `on_app_quit`, which closes the stores.
        let (signalled, quit) = async_channel::bounded(1);
        Main::on_quit_signal(move || {
            let _ = signalled.try_send(());
        });
        cx.spawn(async move |cx| {
            if quit.recv().await.is_ok() {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        // The launch callback is not an update, so what the start defers would wait for one: start
        // in the loop's first turn.
        cx.spawn(async move |cx| cx.update(launch)).detach();
    });
}

fn launch(cx: &mut App) {
    let home = Main::home();
    let ctx = Main::create_context(&home);
    guarded(&ctx, || {
        Main::after_frame(&ctx);
        Debug::log("registering tools");
        let registered = bootstrap::register_tools(&ctx);
        settings::install(&ctx, cx);
        let server = registered.proxy_server.clone();
        rustsuite_proxy::browser_setup::install(move || server(), cx);
        let c = ctx.clone();
        // GPUI polls these after closing the windows, so draining the traffic stores holds no
        // window up.
        cx.on_app_quit(move |_| {
            let c = c.clone();
            async move {
                c.close_stores();
                mcp_client::stop_all();
            }
        })
        .detach();
        start(&ctx, registered, Main::project_arg(&Main::launch_args()), cx);
    });
}

/// With `project` the main window opens at once; without, the startup dialog shows first.
pub fn start(ctx: &Arc<SuiteContext>, registered: Registered, project: Option<PathBuf>, cx: &mut App) {
    if let Some(file) = project {
        let _ = show_main(ctx, registered, cx).update(cx, |_, window, cx| startup::open_project_from_arg(ctx, file, window, cx));
        return;
    }
    Debug::log("showing startup project dialog");
    let trust = Main::startup_defaults(ctx.settings());
    let shown: Rc<RefCell<Option<Entity<ProjectStartupDialog>>>> = Rc::default();
    let (c, slot) = (ctx.clone(), shown.clone());
    let opened = project_startup_dialog::show(&Main::title(), RecentProjects::load(), trust, cx, move |choice, cx| {
        let mode = choice.as_ref().map(|c| c.mode).or_else(|| slot.borrow_mut().take().map(|d| d.read(cx).mode()));
        let mode = mode.map_or("null".to_string(), |m| format!("{m:?}").to_uppercase());
        Debug::log(&format!("startup dialog closed: proceeded={} mode={mode}", choice.is_some()));
        let Some(choice) = choice else {
            cx.quit();
            return;
        };
        guarded(&c, || {
            let _ = show_main(&c, registered, cx).update(cx, |_, window, cx| startup::start_chosen(&c, choice, window, cx));
        });
    });
    match opened {
        Ok((_, dialog)) => {
            *shown.borrow_mut() = Some(dialog);
            cx.activate(true);
        }
        Err(e) => fail(ctx, &e),
    }
}

fn show_main(ctx: &Arc<SuiteContext>, registered: Registered, cx: &mut App) -> AnyWindowHandle {
    Debug::log("building UI (frame.buildUi)");
    let Registered { tools, proxy_server } = registered;
    let (handle, _) = frame::open(ctx, tools, proxy_server, cx).unwrap_or_else(|e| fail(ctx, &e));
    if let Ok(at) = handle.update(cx, |_, window, _| window.viewport_size()) {
        Debug::log(&format!("showing main window ({}x{})", at.width.as_f32() as i32, at.height.as_f32() as i32));
    }
    cx.activate(true);
    Debug::log("main window is visible");
    if let Some(why) = theme::problem() {
        ctx.alert("suite", &why);
        let _ = handle.update(cx, |_, window, cx| ui::message_dialog(window, cx, DialogKind::Warning, "Theme", why));
    }
    handle
}

/// End the process with `code`, the traffic written and the temporary files deleted.
pub(crate) fn exit(ctx: &SuiteContext, code: i32) -> ! {
    ctx.close_stores();
    std::process::exit(code)
}

/// Start the suite again at `scale`.
pub(crate) fn restart(ctx: &Arc<SuiteContext>, scale: f64) {
    // The new one starts MCP servers of its own, which may need what these hold.
    mcp_client::stop_all();
    if UiScale::change_to(scale, &Restart::arguments_for(ctx)) {
        exit(ctx, 0);
    }
    mcp_client::apply(ctx);
}

fn guarded(ctx: &SuiteContext, f: impl FnOnce()) {
    if let Err(p) = Debug::catch(f) {
        fail(ctx, &panic_text(p.as_ref()));
    }
}

/// No box: GPUI shows no more windows once an update has panicked.
fn fail(ctx: &SuiteContext, e: &dyn std::fmt::Display) -> ! {
    Debug::error(&format!("startup failed while building the UI: {e:#}"), None);
    eprintln!("{}", Main::failure_text(e));
    exit(ctx, 1)
}
