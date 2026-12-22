//! The Render view: the response as a browser draws it, out of what was recorded, with no script run and nothing sent. Without
//! a browser it is the text of the page.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::text::TextView;
use gpui_kit::*;
use rustsuite_core::browser::{Page, Session};
use rustsuite_core::core::HttpService;
use rustsuite_core::proxy::{EmbeddedBrowser, ProxyServer};

use super::{MessageEditor, open_response_in_browser, without_title};
use crate::bridge;
use crate::browser_fetch::{self, Arrived, Fetch};
use crate::page_view::{Hands, PageView};
use crate::theme::palette;
use crate::ui::{self, UiFont as _};

/// Rows of a table gone past with the arrow keys are not worth a page each.
const PAUSE: Duration = Duration::from_millis(150);

/// The response on show, drawn or about to be.
pub(super) struct Drawn {
    /// Of the editor when this was begun.
    of: u64,
    session: Arc<Session>,
    page: Option<Result<Arc<Page>, String>>,
    view: Option<Entity<PageView>>,
    /// How many of its parts were requested because the user said so.
    loaded: usize,
    _begins: Task<()>,
}

enum News {
    Changed,
    Page(Result<Arc<Page>, String>),
}

impl MessageEditor {
    fn draw(&self, server: &Arc<ProxyServer>, cx: &mut Context<Self>) -> Option<Drawn> {
        let (of, model) = (self.generation, &self.model);
        let target = model.related_request().map(|r| r.request_target()).unwrap_or_default();
        let session = server.browser().recorded(model.service(), &target, model.message())?;
        let news = bridge::connect(cx, move |e: &mut Self, all: Vec<News>, cx| {
            let Some(drawn) = e.drawn.as_mut().filter(|d| d.of == of) else { return };
            for news in all {
                if let News::Page(page) = news {
                    drawn.page = Some(page);
                }
            }
            if let Some(view) = &drawn.view {
                view.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
        });
        let changes = news.clone();
        session.listen(move |_| {
            changes.post(News::Changed);
        });
        let (timer, of_page) = (cx.background_executor().timer(PAUSE), session.clone());
        let begins = cx.background_executor().spawn(async move {
            timer.await;
            // Not on a thread of the executor: a browser that does not answer would hold it for long.
            std::thread::spawn(move || news.post(News::Page(of_page.draw())));
        });
        Some(Drawn { of, session, page: None, view: None, loaded: 0, _begins: begins })
    }

    pub(super) fn render_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        // Intercept shows both kinds in one editor.
        if self.model.message().is_request() {
            return self.as_text();
        }
        if self.model.message().mime_type() == "JSON" {
            let show = ui::button("editor-render-pretty", "Show in Pretty").on_click(cx.listener(|e, _, _, cx| e.select_view("Pretty", cx)));
            let text = div().text_color(p.muted).child(ui::text("Render draws pages and pictures. Pretty shows JSON best."));
            return centered().child(div().bold_font().child(ui::text("This response is JSON"))).child(text).child(show).into_any_element();
        }
        let server = self.model.context().and_then(|c| c.tools().iter().find_map(|t| t.proxy_server()));
        let Some(server) = server.filter(|_| !self.model.message().body().is_empty()) else { return self.as_text() };
        if self.drawn.as_ref().is_none_or(|d| d.of != self.generation) {
            server.browser().set_scale(window.scale_factor());
            self.drawn = self.draw(&server, cx);
        }
        let Some(drawn) = &mut self.drawn else { return self.as_text() };
        let page = match &drawn.page {
            None => return centered().child(div().text_color(p.muted).child(ui::text("Drawing the response..."))).into_any_element(),
            Some(Err(why)) if why == EmbeddedBrowser::NO_BROWSER => return self.without_browser(window, cx),
            Some(Err(why)) => {
                let why = why.clone();
                return column(self.as_text(), bar().child(div().text_color(p.error_red).child(ui::text(why))));
            }
            Some(Ok(page)) => page.clone(),
        };
        let now = page.now();
        let view = drawn.view.get_or_insert_with(|| cx.new(|cx| PageView::new(page, window, cx))).clone();
        view.update(cx, |v, cx| v.set(Hands::Reader, false, cx));
        if let Some(why) = now.failed.filter(|_| !now.loading).or_else(|| now.lost.then(|| "The browser has ended.".into())) {
            let again = ui::button("editor-render-again", "Draw it again").on_click(cx.listener(|e, _, _, cx| {
                e.drawn = None;
                cx.notify();
            }));
            return column(self.as_text(), bar().child(div().flex_1().text_color(p.error_red).child(ui::text(why))).child(again));
        }
        // It has not come to be shown: it is of a kind that is saved.
        if !now.loading && now.going.is_empty() && !now.url.starts_with("http") {
            return column(
                self.as_text(),
                bar().child(div().text_color(p.muted).child(ui::text("A browser saves this kind of response and shows no page for it. This is its text."))),
            );
        }
        let missing = drawn.session.missing();
        let (text, load) = if missing.is_empty() {
            let text = match drawn.loaded {
                0 => "Drawn from what was recorded, with nothing sent. Scripts are off.".to_string(),
                n => format!("Requested {n} through the proxy. Scripts are off."),
            };
            (text, None)
        } else {
            let load = ui::button_tip("editor-render-load", if missing.len() == 1 { "Load it" } else { "Load them" }, "Request what is missing, through the proxy");
            (
                asks(&missing),
                Some(load.on_click(cx.listener(|e, _, _, cx| {
                    if let Some(drawn) = &mut e.drawn {
                        drawn.loaded += drawn.session.missing().len();
                        drawn.session.load_missing();
                    }
                    cx.notify();
                }))),
            )
        };
        let text = div().flex_1().min_w_0().text_color(p.muted).child(ui::text(text));
        column(view, bar().child(text).children(load))
    }

    /// The page as text, with what fetches the browser under it.
    fn without_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let fetch = browser_fetch::shared(cx);
        if !std::mem::replace(&mut self.awaits_browser, true) {
            self._subs.push(cx.observe(&fetch, |_, _, cx| cx.notify()));
            self._subs.push(cx.subscribe_in(&fetch, window, |e, _, _: &Arrived, _, cx| {
                e.drawn = None;
                cx.notify();
            }));
        }
        let offer = self.model.context().map(|ctx| Fetch::offer(&fetch, ctx, cx));
        column(self.as_text(), bar().py(px(8.)).children(offer))
    }

    /// Nothing is fetched, and links are inert.
    fn as_text(&mut self) -> AnyElement {
        if self.render_cache.as_ref().is_none_or(|(g, _)| *g != self.generation) {
            self.render_cache = Some((self.generation, without_title(self.model.render_html()).into()));
        }
        let html = self.render_cache.as_ref().map(|(_, h)| h.clone()).unwrap_or_default();
        div()
            .size_full()
            .border_1()
            .border_color(ui::grid())
            .bg(palette().bg)
            .child(
                TextView::html("editor-render", html).selectable(true).scrollable(true).image_source(|_| ImageSource::Custom(Arc::new(|_, _| None))).on_link_click(|_, _, _, _| {}),
            )
            .into_any_element()
    }

    pub(super) fn render_in_browser(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        ui::button_tip("editor-render-open", "Open in browser", "Show it in a browser window, with its scripts").on_click(cx.listener(|e, _, window, cx| {
            open_response_in_browser(e.model.service(), e.model.related_request(), Some(e.model.message()), window, cx);
        }))
    }
}

/// What loading the missing parts would do.
fn asks(missing: &[String]) -> String {
    let hosts: BTreeSet<String> = missing.iter().filter_map(|url| HttpService::parse(url)).map(|s| s.host().to_string()).collect();
    let to = match hosts.first() {
        Some(host) if hosts.len() == 1 => host.clone(),
        _ => format!("{} hosts", hosts.len()),
    };
    match missing.len() {
        1 => format!("1 part was never recorded. Loading it sends a request to {to}."),
        n => format!("{n} parts were never recorded. Loading them sends {n} requests to {to}."),
    }
}

fn centered() -> Div {
    let p = palette();
    div().size_full().flex().flex_col().items_center().justify_center().gap(px(10.)).p(px(16.)).bg(p.content).plain_font().text_color(p.text)
}

fn bar() -> Div {
    let p = palette();
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(ui::tall(30.)))
        .px(px(10.))
        .py(px(4.))
        .border_t_1()
        .border_color(ui::grid())
        .bg(p.bg)
        .plain_font()
        .text_color(p.text)
}

fn column(content: impl IntoElement, bar: Div) -> AnyElement {
    div().size_full().flex().flex_col().child(div().flex_1().min_h_0().child(content)).child(bar).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::asks;

    #[test]
    fn what_loading_sends_is_said_with_where() {
        let urls = |all: &[&str]| all.iter().map(|u| u.to_string()).collect::<Vec<_>>();
        assert_eq!(asks(&urls(&["http://a.test/x"])), "1 part was never recorded. Loading it sends a request to a.test.");
        assert_eq!(asks(&urls(&["http://a.test/x", "https://a.test/y", "http://b.test/"])), "3 parts were never recorded. Loading them sends 3 requests to 2 hosts.");
    }
}
