//! Opening the test browser through the proxy, and downloading it first where it is missing.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::progress::Progress;
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::{BrowserSetup, EmbeddedBrowser, Fetched, OpenResult, ProxyServer};
use rustsuite_ui::message_editor::ResponseStager;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, shell, windows};

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

pub const NOT_RUNNING: &str = "The proxy is not running, so the browser cannot be launched.";

/// Call once at start: hooks the proxy into "Open response in browser", and explains a browser that
/// quits early. `server` is asked each time, as the proxy may have none.
pub fn install(server: impl Fn() -> Option<Arc<ProxyServer>> + Send + Sync + 'static, cx: &mut App) {
    let server = Arc::new(server);
    let port = server.clone();
    cx.set_global(ResponseStager {
        running_port: Arc::new(move || port()?.running_port()),
        stage_show: Arc::new(move |real: Option<&str>, bytes: Vec<u8>| server().map_or_else(String::new, |s| s.stage_show(real, bytes))),
    });
    EmbeddedBrowser::set_on_start_failure(Some(Arc::new(|why: &str| {
        let why = why.to_string();
        bridge::invoke_later(move |cx| {
            let Some(window) = cx.active_window().or_else(|| shell::main_window(cx)) else { return };
            let _ = window.update(cx, move |_, window, cx| ui::message_dialog(window, cx, DialogKind::Warning, BrowserSetup::OPEN_TITLE, why));
        });
    })));
}

pub fn launch_browser(ctx: &Arc<SuiteContext>, server: Option<Arc<ProxyServer>>, window: &mut Window, cx: &mut App) {
    match server {
        Some(server) => open(ctx, server, window, cx),
        None => ui::message_dialog(window, cx, DialogKind::Warning, BrowserSetup::OPEN_TITLE, NOT_RUNNING),
    }
}

pub fn open(ctx: &Arc<SuiteContext>, server: Arc<ProxyServer>, window: &mut Window, cx: &mut App) {
    let (ctx, owner) = (ctx.clone(), window.window_handle());
    cx.spawn(async move |cx| {
        let (c, s) = (ctx.clone(), server.clone());
        let result = cx.background_executor().spawn(async move { BrowserSetup::open(&c, &s) }).await;
        let _ = owner.update(cx, move |_, window, cx| match result {
            OpenResult::Opened => {}
            OpenResult::Warning(text) => ui::message_dialog(window, cx, DialogKind::Warning, BrowserSetup::OPEN_TITLE, text),
            OpenResult::Fetch => {
                let relaunch = {
                    let ctx = ctx.clone();
                    Box::new(move |window: &mut Window, cx: &mut App| relaunch(ctx, server, window, cx))
                };
                fetch_then(ctx, BrowserSetup::OPEN_TITLE, BrowserSetup::OPEN_QUESTION, relaunch, window, cx);
            }
        });
    })
    .detach();
}

fn relaunch(ctx: Arc<SuiteContext>, server: Arc<ProxyServer>, window: &mut Window, cx: &mut App) {
    let owner = window.window_handle();
    cx.spawn(async move |cx| {
        let err = cx.background_executor().spawn(async move { BrowserSetup::open_fetched(&ctx, &server) }).await;
        if let Some(text) = err {
            let _ = owner.update(cx, move |_, window, cx| ui::message_dialog(window, cx, DialogKind::Warning, BrowserSetup::OPEN_TITLE, text));
        }
    })
    .detach();
}

/// Asks, downloads with a progress window, then runs `then`.
pub fn fetch_then(ctx: Arc<SuiteContext>, title: &'static str, question: &'static str, then: Then, window: &mut Window, cx: &mut App) {
    let then = RefCell::new(Some(then));
    let [download, cancel] = BrowserSetup::CHOICES;
    OptionDialog::new(title).kind(DialogKind::Question).buttons(&[cancel, download]).primary(1).show(
        window,
        cx,
        move |_, _| div().flex().flex_col().children(question.split('\n').map(|l| div().child(ui::text(l.to_string())))).into_any_element(),
        move |answer, window, cx| {
            if answer != Some(1) {
                return;
            }
            if let Some(then) = then.borrow_mut().take() {
                Download::open(ctx.clone(), title, then, window, cx);
            }
        },
    );
}

enum Report {
    Shown(String, Option<i32>),
    Done(Fetched),
}

pub struct Download {
    step: SharedString,
    /// 0..=1000, `None` while the size is unknown.
    value: Option<i32>,
    cancelled: Arc<AtomicBool>,
    title: &'static str,
    then: Option<Then>,
    owner: AnyWindowHandle,
}

impl Download {
    fn open(ctx: Arc<SuiteContext>, title: &'static str, then: Then, owner: &mut Window, cx: &mut App) {
        let fh = ui::font_height();
        let height = 15.0 + fh + 10.0 + 8.0 + 10.0 + (fh + 6.0) + 15.0;
        let owner_handle = owner.window_handle();
        let _ = windows::open(BrowserSetup::PROGRESS_TITLE, size(px(390.), px(height)), Some(owner), cx, move |window, cx| {
            cx.new(|cx| Download::new(ctx, title, then, owner_handle, window, cx))
        });
    }

    fn new(ctx: Arc<SuiteContext>, title: &'static str, then: Then, owner: AnyWindowHandle, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cancelled = Arc::new(AtomicBool::new(false));
        let poster = bridge::connect_in(window, cx, |this: &mut Download, reports: Vec<Report>, window, cx| {
            for r in reports {
                this.report(r, window, cx);
            }
        });
        // Closing the window presses Cancel.
        let me = cx.entity().downgrade();
        windows::on_close(window, cx, move |_, cx| {
            let _ = me.update(cx, |d, cx| d.cancel(cx));
            false
        });
        let shown = poster.clone();
        BrowserSetup::fetch(
            ctx,
            cancelled.clone(),
            move |step, value| {
                shown.post(Report::Shown(step.to_string(), value));
            },
            move |end| {
                poster.post(Report::Done(end));
            },
        );
        Download { step: BrowserSetup::STARTING.into(), value: Some(0), cancelled, title, then: Some(then), owner }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        self.step = BrowserSetup::CANCELLING.into();
        cx.notify();
    }

    fn report(&mut self, report: Report, window: &mut Window, cx: &mut Context<Self>) {
        match report {
            Report::Shown(_, _) if self.cancelled.load(Ordering::SeqCst) => {}
            Report::Shown(step, value) => {
                self.step = step.into();
                self.value = value;
                cx.notify();
            }
            Report::Done(end) => {
                window.remove_window();
                let (title, then, owner) = (self.title, self.then.take(), self.owner);
                cx.defer(move |cx| {
                    let _ = owner.update(cx, move |_, window, cx| match end {
                        Fetched::Cancelled => {}
                        Fetched::Failed(text) => ui::message_dialog(window, cx, DialogKind::Warning, title, text),
                        Fetched::Done => {
                            if let Some(then) = then {
                                then(window, cx);
                            }
                        }
                    });
                });
            }
        }
    }
}

impl Render for Download {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let cancelled = self.cancelled.load(Ordering::SeqCst);
        let bar = match self.value {
            Some(v) => div().w_full().h(px(8.)).bg(p.surface_2).child(div().h_full().w(relative(v.clamp(0, 1000) as f32 / 1000.0)).bg(p.accent)).into_any_element(),
            None => Progress::new("download-bar").loading(true).color(p.accent).h(px(8.)).into_any_element(),
        };
        let cancel = ui::button("download-cancel", BrowserSetup::CANCEL).disabled(cancelled).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx)));
        div()
            .size_full()
            .bg(p.bg)
            .p(px(15.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().plain_font().line_height(px(ui::font_height())).text_color(p.text).child(ui::text(self.step.clone())))
            .child(bar)
            .child(div().flex().justify_end().child(cancel))
    }
}
