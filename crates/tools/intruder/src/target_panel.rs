//! The attack's target URL, and whether the Host header follows it.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::HttpService;
use rustsuite_core::intruder as model;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, val};

use crate::Changed;

pub const DEFAULT_TARGET: &str = "http://localhost:80";

pub struct TargetPanel {
    url: Entity<InputState>,
    update_host: bool,
    locked: bool,
}

impl EventEmitter<Changed> for TargetPanel {}

impl TargetPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url = cx.new(|cx| ui::field_state(DEFAULT_TARGET, window, cx).placeholder("https://host"));
        cx.subscribe(&url, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.emit(Changed);
            }
        })
        .detach();
        TargetPanel { url, update_host: true, locked: false }
    }

    pub fn lock(&mut self, cx: &mut Context<Self>) {
        self.locked = true;
        self.url.update(cx, |s, cx| s.set_readonly(true, cx));
        cx.notify();
    }

    pub fn text(&self, cx: &App) -> String {
        self.url.read(cx).value().to_string()
    }

    pub fn set_text(&mut self, s: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.url.update(cx, |f, cx| f.set_value(s.to_string(), window, cx));
        // `set_value` tells nobody.
        cx.emit(Changed);
    }

    pub fn set_update_host_header(&mut self, on: bool, cx: &mut Context<Self>) {
        self.update_host = on;
        cx.emit(Changed);
        cx.notify();
    }

    pub fn set(&mut self, svc: Option<&HttpService>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(svc) = svc {
            self.set_text(&svc.url(), window, cx);
        }
    }

    pub fn update_host_header(&self) -> bool {
        self.update_host
    }

    pub fn service(&self, cx: &App) -> HttpService {
        model::target_service(&self.text(cx))
    }
}

impl Render for TargetPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let field = ui::field(&self.url).when(self.locked, |f| f.bg(p.bg));
        let tick = ui::check("target-host", "Update Host header to match target", self.update_host)
            .disabled(self.locked)
            .on_change(val(cx, |v: &mut Self, on: bool, _, cx| v.set_update_host_header(on, cx)));
        div()
            .flex()
            .items_center()
            .w_full()
            .gap(px(10.))
            .child(ui::label("Target").flex_none())
            .child(div().id("target-url").flex_1().min_w_0().map(|d| ui::tooltip(d, ui::tip("URL of the target server for the attack"))).child(field))
            .child(
                div()
                    .id("target-host-tip")
                    .flex_none()
                    .pl(px(2.))
                    .pr(px(2.))
                    .map(|d| ui::tooltip(d, ui::tip("Update the request's Host header to match the target URL")))
                    .child(tick),
            )
    }
}
