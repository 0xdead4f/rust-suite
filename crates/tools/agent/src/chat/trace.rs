//! What the open chat did, in figures: what it used, where it went and every step, those of its subagents included.

use std::ops::Range;
use std::slice;

use gpui_kit::component::chart::BarChart;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::State;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::trace::{self, Address, Did, Entry, How, Tokens, Totals, Used};
use rustsuite_core::core::group_thousands;
use rustsuite_core::ui::AlertsPanel;
use rustsuite_ui::theme::{RADIUS, hex, is_dark, palette};
use rustsuite_ui::ui::{self, UiFont as _};
use rustsuite_ui::{empty_state, glyphs};

use super::Chat;
use super::conversation::{dollars, first_line, short, telling};
use super::folds::pill;
use super::logged;

const NONE: &str = "Each request to the model and each call of a tool is listed here from the next question on, with its time, tokens and addresses.";
/// The rows a list shows before it scrolls.
const MOST_ADDRESSES: usize = 8;
const MOST_STEPS: usize = 16;

/// The trace of the open chat as it was last read.
/// ponytail: read and added up anew with each change of the chat, while it is on show; keep running sums if traces grow past some thousand steps.
pub struct Traced {
    entries: Vec<Entry>,
    /// Of each entry that is a request to the model, which one it is, from 1.
    numbers: Vec<Option<usize>>,
    totals: Totals,
    tools: Vec<Used>,
    addresses: Vec<Address>,
}

/// A bar of the charts.
struct Request {
    number: usize,
    tokens: Tokens,
    title: SharedString,
}

impl Traced {
    pub fn new(entries: Vec<Entry>) -> Self {
        let mut asked = 0;
        let number = |e: &Entry| {
            matches!(e.step.did, Did::Asked { .. }).then(|| {
                asked += 1;
                asked
            })
        };
        Traced { numbers: entries.iter().map(number).collect(), totals: trace::totals(&entries), tools: trace::tools(&entries), addresses: trace::addresses(&entries), entries }
    }

    fn requests(&self) -> impl Iterator<Item = Request> {
        self.entries.iter().zip(&self.numbers).filter_map(|(e, number)| {
            let (Some(number), Did::Asked { tokens, .. }) = (*number, &e.step.did) else { return None };
            let by = e.agent.as_ref().map(|agent| format!(" by {}", written_out(agent))).unwrap_or_default();
            Some(Request { number, tokens: *tokens, title: format!("Request {number}{by}, {}", AlertsPanel::time_text(e.step.at)).into() })
        })
    }
}

fn count(n: u64) -> String {
    group_thousands(i64::try_from(n).unwrap_or(i64::MAX))
}

/// Told by tenths while whole thousands would hide much of it.
fn amount(n: u64) -> String {
    if (1_000..10_000).contains(&n) { format!("{:.1}k", (n / 100) as f64 / 10.) } else { short(n) }
}

/// "3 calls", "1 call".
fn many(n: u64, one: &str) -> String {
    format!("{} {one}{}", count(n), if n == 1 { "" } else { "s" })
}

fn lasted(millis: u64) -> String {
    match millis {
        0..1_000 => format!("{millis} ms"),
        1_000..60_000 => format!("{:.1} s", (millis / 100) as f64 / 10.),
        60_000..3_600_000 => format!("{} min {} s", millis / 60_000, millis / 1_000 % 60),
        _ => format!("{} h {} min", millis / 3_600_000, millis / 60_000 % 60),
    }
}

/// How much of `whole` is `part`, in percent.
fn share(part: u64, whole: u64) -> u64 {
    (part as f64 / whole.max(1) as f64 * 100.).round() as u64
}

/// What has data in it. The blue of the controls is too dark on a dark page.
fn ink() -> Hsla {
    if is_dark() { hex(0x4C8FCB) } else { palette().control }
}

/// A figure with its name over it, and what there is to add under it.
fn tile(name: &'static str, figure: String, more: Option<String>) -> Stateful<Div> {
    let p = palette();
    let label = more.iter().fold(format!("{name}: {figure}"), |all, more| format!("{all}, {more}"));
    div()
        .id(name)
        .role(Role::Group)
        .aria_label(label)
        .flex_1()
        .min_w(px(ui::em(140.)))
        .max_w(px(ui::em(200.)))
        .flex()
        .flex_col()
        .px(px(10.))
        .py(px(8.))
        .rounded(px(8.))
        .border_1()
        .border_color(p.border)
        .bg(p.bg)
        .child(div().truncate().text_color(p.muted).child(ui::text(name)))
        .child(div().truncate().bold_font().text_size(px(ui::font_size() * 1.5)).child(ui::text(figure)))
        .child(div().truncate().text_color(p.muted).child(ui::text(more.unwrap_or_default())))
}

fn tiles(t: &Totals, went: &[Address]) -> Div {
    let some = |n: u64, text: String| (n > 0).then_some(text);
    let failed = |n: usize| some(n as u64, format!("{n} failed"));
    let Tokens { input, cached, output, reasoning } = t.tokens;
    let attacks = went.iter().filter(|a| a.how == How::Attacked).map(|a| a.requests).sum();
    div()
        .flex()
        .flex_wrap()
        .gap(px(8.))
        .child(tile("Model requests", count(t.asked as u64), failed(t.unanswered)))
        .child(tile("Input tokens", amount(input), some(cached, format!("{}% from cache", share(cached, input)))))
        .child(tile("Output tokens", amount(output), some(reasoning, format!("{} reasoning", amount(reasoning)))))
        .children((t.cost > 0.).then(|| tile("Cost", dollars(t.cost), None)))
        .child(tile("Tool calls", count(t.calls as u64), failed(t.failed)))
        .child(tile("Requests to sites", count(t.sent), some(attacks, format!("up to {} in attacks", count(attacks)))))
        .child(tile("Time at work", lasted(t.took), some(t.waited / 1_000, format!("{} waiting for you", lasted(t.waited)))))
}

fn chart(id: &'static str, title: &'static str, requests: Vec<Request>, of: fn(&Tokens) -> u64) -> Div {
    let (color, tip) = (ink(), px(3.));
    let bars = BarChart::new(requests)
        .id(id)
        .accessibility_label(title)
        .band(|r| r.number.to_string())
        .value(move |r| of(&r.tokens) as f64)
        .fill(move |_, _, _, _| color)
        .corner_radii(Corners { top_left: tip, top_right: tip, ..Default::default() })
        .max_band_width(px(24.))
        .band_tick_count(6)
        .value_axis(true)
        .value_tick_count(3)
        .value_tick_format(|n| amount(n as u64))
        .grid_dashed(false)
        .appear(false)
        .tooltip_title(|r| r.title.clone())
        .tooltip_value(|_, n| format!("{} tokens", count(n as u64)).into());
    div().flex_1().min_w(px(ui::em(240.))).flex().flex_col().gap(px(6.)).child(ui::bold(title)).child(div().h(px(ui::tall(130.))).child(bars))
}

/// How high a row of the lists is.
fn row_height() -> Pixels {
    px(ui::tall(22.))
}

fn row(id: impl Into<ElementId>, label: String) -> Stateful<Div> {
    div().id(id).role(Role::ListItem).aria_label(label).w_full().h(row_height()).flex().items_center().gap(px(8.)).px(px(8.))
}

/// What a row says it has in the log: nothing when it has nothing there.
fn mark(mut numbers: impl ExactSizeIterator<Item = i32>, attack: bool) -> String {
    match (numbers.next(), numbers.len()) {
        _ if attack => "Results".into(),
        (None, _) => String::new(),
        (Some(first), 0) => format!("#{first}"),
        (Some(first), more) => format!("#{first} +{more}"),
    }
}

/// End a row with its `mark`, and let a press on it `open` what that stands for.
fn opens(row: Stateful<Div>, mark: String, window: &mut Window, cx: &mut App, open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> AnyElement {
    let nothing = mark.is_empty();
    let row = row.child(right(80., mark).flex_none().text_color(ink()));
    if nothing {
        return row.into_any_element();
    }
    let row = ui::tab_stop(row, true, true).role(Role::Button).cursor_pointer().hover(|s| s.bg(palette().surface)).on_click(open);
    ui::observed(ui::tooltip(row, "Show the request and its response"), None, true, window, cx).into_any_element()
}

/// A part of the page under its name.
fn part(name: String, content: impl IntoElement) -> Div {
    let p = palette();
    let framed = div().w_full().rounded(px(RADIUS)).border_1().border_color(p.border).overflow_hidden().child(content);
    div().flex().flex_col().gap(px(6.)).child(ui::bold(&name)).child(framed)
}

/// A column of a row, which gives way where the page is narrow.
fn right(width: f32, text: String) -> Div {
    div().w(px(ui::em(width))).min_w_0().truncate().text_right().child(ui::text(text))
}

fn tools(used: &[Used], cx: &App) -> Div {
    let p = palette();
    let most = used.iter().map(|u| u.calls).max().unwrap_or(1);
    let rows = used.iter().enumerate().map(|(i, u)| {
        let (name, calls, took) = (written_out(&u.tool), many(u.calls as u64, "call"), lasted(u.took));
        let failed = if u.failed > 0 { format!("{} failed", u.failed) } else { String::new() };
        let bar = div().h(px(8.)).w(relative(u.calls as f32 / most as f32)).min_w(px(2.)).rounded_r(px(3.)).bg(ink());
        row(("agent-trace-tool", i), format!("{name}: {calls}, {failed}, {took}"))
            .child(div().flex_none().w(px(ui::em(130.))).truncate().mono_font(cx).child(ui::text(name)))
            .child(div().flex_1().min_w_0().child(bar))
            .child(right(60., calls))
            .child(right(50., failed).text_color(p.error_red))
            .child(right(70., took).text_color(p.muted))
    });
    div().flex().flex_col().children(rows)
}

impl Chat {
    /// Put the trace in place of the conversation, or the other way round.
    pub(super) fn show_trace(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.traced = on;
        self.refresh(window, cx);
    }

    pub(super) fn trace_page(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = palette();
        let t = self.shown.trace.as_ref()?;
        if t.entries.is_empty() {
            return Some(empty_state::general(Some(glyphs::clock(40., p.muted)), 20., "Nothing traced yet", NONE, 440., p.content, Vec::new()).into_any_element());
        }
        // One bar says no more than the figure above it.
        let charts = (t.totals.asked > 1).then(|| {
            let input = chart("agent-trace-input", "Input tokens by request", t.requests().collect(), |t| t.input);
            let output = chart("agent-trace-output", "Output tokens by request", t.requests().collect(), |t| t.output);
            div().flex().flex_wrap().gap(px(16.)).child(input).child(output)
        });
        let list = |id: &'static str, count: usize, most: usize, rows: fn(&mut Self, Range<usize>, &mut Window, &mut Context<Self>) -> Vec<AnyElement>, cx: &mut Context<Self>| {
            div().h(row_height() * count.min(most) as f32).child(uniform_list(id, count, cx.processor(rows)).size_full())
        };
        let (went, steps) = (t.addresses.len(), t.entries.len());
        let page = div()
            .w_full()
            .max_w(px(900.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(16.))
            .p(px(12.))
            .plain_font()
            .text_color(p.text)
            .child(tiles(&t.totals, &t.addresses))
            .children(charts)
            .when(!t.tools.is_empty(), |d| d.child(part("Tools".into(), tools(&t.tools, cx))))
            .when(went > 0, |d| d.child(part(format!("Addresses ({went})"), list("agent-trace-addresses", went, MOST_ADDRESSES, Self::address_rows, cx))))
            .child(part(format!("Steps ({steps})"), list("agent-trace-steps", steps, MOST_STEPS, Self::step_rows, cx)));
        Some(ui::scroll_column("agent-trace", page).into_any_element())
    }

    fn address_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette();
        let Some(t) = &self.shown.trace else { return Vec::new() };
        let shown = t.addresses.iter().enumerate().skip(range.start).take(range.len());
        let one = |(i, a): (usize, &Address)| {
            let (how, requests) = match a.how {
                How::Sent => ("Sent", many(a.requests, "request")),
                // It may have been stopped before the last.
                How::Attacked => ("Attack", format!("up to {}", many(a.requests, "request"))),
                How::Read => ("Read", many(a.requests, "time")),
            };
            let (method, url) = (written_out(&a.method), written_out(&a.url));
            let statuses = a.statuses.iter().map(i32::to_string).collect::<Vec<_>>().join(", ");
            let mark = mark(a.logged.iter().copied(), a.how == How::Attacked);
            let row = row(("agent-trace-address", i), format!("{how} {method} {url}, {requests}, {statuses}, {mark}"))
                .child(div().flex_none().w(px(ui::em(40.))).text_color(p.muted).child(ui::text(how)))
                .child(div().flex_none().w(px(ui::em(50.))).truncate().mono_font(cx).child(ui::text(method)))
                .child(div().flex_1().min_w(px(ui::em(60.))).truncate().mono_font(cx).child(ui::text(url)))
                .child(div().flex_none().text_color(p.muted).child(ui::text(statuses)))
                .child(right(130., requests));
            let open = cx.listener(move |v, _: &ClickEvent, window, cx| {
                let Some((t, a)) = v.shown.trace.as_ref().and_then(|t| Some((t, t.addresses.get(i)?))) else { return };
                let ctx = &v.agent.ctx;
                logged::open(ctx, &trace::logged(&t.entries, &ctx.store().all(), |visit| a.covers(visit)), window, cx);
            });
            opens(row, mark, window, cx, open)
        };
        shown.map(one).collect()
    }

    fn step_rows(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = palette();
        let Some(t) = &self.shown.trace else { return Vec::new() };
        let shown = t.entries.iter().zip(&t.numbers).enumerate().skip(range.start).take(range.len());
        let one = |(i, (e, number)): (usize, (&Entry, &Option<usize>))| {
            let (name, about, wrong) = match &e.step.did {
                Did::Asked { model, tokens, cost, error } => {
                    let mut about = written_out(model);
                    if error.is_none() || tokens.input > 0 {
                        about.push_str(&format!(", {} in", count(tokens.input)));
                        if tokens.cached > 0 {
                            about.push_str(&format!(" ({}% cached)", share(tokens.cached, tokens.input)));
                        }
                        about.push_str(&format!(", {} out", count(tokens.output)));
                    }
                    if *cost > 0. {
                        about.push_str(&format!(", {}", dollars(*cost)));
                    }
                    (format!("Request {}", number.unwrap_or_default()), about, error.as_ref().map(|e| first_line(e, 80)))
                }
                Did::Called { tool, ok, .. } => {
                    let wrong = match (e.step.took, self.shown.state) {
                        (Some(_), _) => (!ok).then(|| "Failed".to_string()),
                        (None, State::Idle) => Some("Not finished".into()),
                        (None, _) => None,
                    };
                    (written_out(tool), telling(&e.input()), wrong)
                }
            };
            let time = AlertsPanel::time_text(e.step.at);
            let took = e.step.took.map_or_else(|| if self.shown.state == State::Idle { String::new() } else { "Running".into() }, lasted);
            let agent = e.agent.as_ref().map(|agent| first_line(agent, 40));
            let by = agent.iter().map(|agent| format!(" by {agent}")).collect::<String>();
            let visits = if let Did::Called { visits, .. } = &e.step.did { visits.as_slice() } else { &[] };
            let logs: Vec<_> = visits.iter().flat_map(|v| v.logged.iter().copied()).collect();
            let mark = mark(logs.into_iter(), visits.iter().any(|v| v.how == How::Attacked));
            let label = format!("{time}, {name}{by}, {about}, {}, {took}, {mark}", wrong.as_deref().unwrap_or("done"));
            let row = row(("agent-trace-step", i), label)
                .when(i % 2 == 1, |d| d.bg(ui::zebra()))
                .child(div().flex_none().w(px(ui::em(66.))).text_color(p.muted).child(ui::text(time)))
                .children(agent.map(|agent| pill(agent, p.muted)))
                .child(div().min_w_0().max_w(px(ui::em(150.))).truncate().when(number.is_none(), |d| d.mono_font(cx)).child(ui::text(name)))
                .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(ui::text(about)))
                .children(wrong.map(|wrong| div().min_w_0().max_w(relative(0.4)).truncate().text_color(p.error_red).child(ui::text(wrong))))
                .child(right(65., took).text_color(p.muted));
            let open = cx.listener(move |v, _: &ClickEvent, window, cx| {
                let Some(step) = v.shown.trace.as_ref().and_then(|t| t.entries.get(i)) else { return };
                let ctx = &v.agent.ctx;
                logged::open(ctx, &trace::logged(slice::from_ref(step), &ctx.store().all(), |_| true), window, cx);
            });
            opens(row, mark, window, cx, open)
        };
        shown.map(one).collect()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: the `test` of `gpui_kit::*` would shadow `#[test]`.
    use super::{amount, lasted, many, mark, share};

    #[test]
    fn figures_are_told_in_words() {
        assert_eq!([0, 999, 1_250, 59_999, 60_000, 3_599_999, 3_660_000].map(lasted), ["0 ms", "999 ms", "1.2 s", "59.9 s", "1 min 0 s", "59 min 59 s", "1 h 1 min"]);
        assert_eq!([many(1, "call"), many(1_200, "call")], ["1 call", "1,200 calls"]);
        assert_eq!([905, 1_810, 9_999, 12_345].map(amount), ["905", "1.8k", "9.9k", "12k"]);
        assert_eq!((share(1, 3), share(0, 0)), (33, 0));
        assert_eq!([&[][..], &[7], &[7, 9, 12]].map(|n| mark(n.iter().copied(), false)), ["", "#7", "#7 +2"]);
    }
}
