//! The suite's own browser on its way: one download, whichever views show it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::progress::Progress;
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::{BrowserInstaller, BrowserSetup, Fetched};

use crate::bridge;
use crate::theme::palette;
use crate::ui::{self, UiFont as _};

#[derive(Default)]
pub struct Fetch {
    /// What it is at, and how far, of 1000, where that is known.
    step: Option<(SharedString, Option<i32>)>,
    failed: Option<String>,
    cancelled: Arc<AtomicBool>,
}

struct Shared(Entity<Fetch>);

impl Global for Shared {}

/// The browser is there.
pub struct Arrived;

impl EventEmitter<Arrived> for Fetch {}

enum Report {
    Step(String, Option<i32>),
    Done(Fetched),
}

pub fn shared(cx: &mut App) -> Entity<Fetch> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let fetch = cx.new(|_| Fetch::default());
    cx.set_global(Shared(fetch.clone()));
    fetch
}

impl Fetch {
    pub fn is_running(&self) -> bool {
        self.step.is_some()
    }

    pub fn start(&mut self, ctx: &Arc<SuiteContext>, cx: &mut Context<Self>) {
        if self.is_running() {
            return;
        }
        *self = Fetch { step: Some((BrowserSetup::STARTING.into(), Some(0))), ..Fetch::default() };
        let poster = bridge::connect(cx, |fetch: &mut Fetch, reports, cx| {
            for report in reports {
                match report {
                    Report::Step(step, value) => fetch.step = Some((step.into(), value)),
                    Report::Done(end) => {
                        fetch.step = None;
                        match end {
                            Fetched::Done => cx.emit(Arrived),
                            Fetched::Failed(why) => fetch.failed = Some(why),
                            Fetched::Cancelled => {}
                        }
                    }
                }
            }
            cx.notify();
        });
        let steps = poster.clone();
        BrowserSetup::fetch(
            ctx.clone(),
            self.cancelled.clone(),
            move |step, value| {
                steps.post(Report::Step(step.into(), value));
            },
            move |end| {
                poster.post(Report::Done(end));
            },
        );
        cx.notify();
    }

    /// What there is to say of the browser that is missing, with the button that fetches it.
    pub fn offer(fetch: &Entity<Fetch>, ctx: &Arc<SuiteContext>, cx: &App) -> AnyElement {
        let p = palette();
        let of = fetch.read(cx);
        let column = div().id("browser-fetch").w_full().max_w(px(ui::em(380.))).flex().flex_col().gap(px(12.)).plain_font().text_color(p.text);
        if let Some((step, value)) = &of.step {
            let cancelled = of.cancelled.load(Ordering::SeqCst);
            let bar = match value {
                Some(v) => {
                    div().w_full().h(px(6.)).rounded_full().bg(p.surface_2).child(div().h_full().rounded_full().w(relative(*v as f32 / 1000.)).bg(p.accent)).into_any_element()
                }
                None => Progress::new("browser-fetch-bar").loading(true).color(p.accent).h(px(6.)).into_any_element(),
            };
            let step = if cancelled { BrowserSetup::CANCELLING.into() } else { step.clone() };
            let cancel = ui::button("browser-fetch-cancel", BrowserSetup::CANCEL).disabled(cancelled).on_click({
                let fetch = fetch.clone();
                move |_, _, cx| {
                    fetch.update(cx, |f, cx| {
                        f.cancelled.store(true, Ordering::SeqCst);
                        cx.notify();
                    })
                }
            });
            let text = "RustSuite needs its own Chromium to show pages. This is required only once.";
            return column.child(ui::text(text)).child(div().text_color(p.muted).child(ui::text(step))).child(bar).child(div().flex().child(cancel)).into_any_element();
        }
        let text = if BrowserInstaller::supported() {
            "RustSuite needs its own Chromium to show pages, about 250 MB. This is required only once.".to_string()
        } else {
            format!("No Chromium-based browser was found, and RustSuite's own supports {} only. Install Chrome or Chromium.", BrowserInstaller::PLATFORMS)
        };
        let failed = of.failed.as_ref().map(|why| div().text_color(p.error_red).child(ui::text(why.clone())));
        let get = BrowserInstaller::supported().then(|| {
            let (fetch, ctx) = (fetch.clone(), ctx.clone());
            div().flex().child(ui::primary_button("browser-fetch-start", "Download", None).on_click(move |_, _, cx| fetch.update(cx, |f, cx| f.start(&ctx, cx))))
        });
        column.child(ui::text(text)).children(failed).children(get).into_any_element()
    }
}
