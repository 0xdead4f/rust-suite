//! The dialog that starts a crawl.

use gpui_kit::component::input::{InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::core::{HttpMessage, HttpService, ResourcePool, Settings, split_url};
use rustsuite_core::crawler::{CrawlOptions, Parameters, start_of};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::theme::{RADIUS, palette};
use rustsuite_ui::ui::{self, ComboState, FormRow, OptionDialog, UiFont as _};

/// Where a crawl starts.
pub type Start = (HttpService, HttpMessage);

/// The options of the crawl started last.
const OPTIONS: &str = "scanner.crawl";
/// In the order of [`SAME`].
const PARAMETERS: [Parameters; 3] = [Parameters::UseAll, Parameters::IgnoreValues, Parameters::IgnoreAll];
const SAME: [&str; 3] = ["Its whole address is", "Its path and the names of its parameters are", "Its path is"];

type Tick = (&'static str, &'static str, fn(&mut CrawlOptions) -> &mut bool);
const TICKS: [Tick; 12] = [
    ("forms", "Submit forms, with made-up values", |o| &mut o.forms),
    ("post-forms", "Those that POST too", |o| &mut o.post_forms),
    ("logout", "Leave alone what looks like a sign-in or sign-out", |o| &mut o.avoid_logout),
    ("cookies", "Send back the cookies the site sets", |o| &mut o.accept_cookies),
    ("referer", "Say in Referer where a link was found", |o| &mut o.send_referer),
    ("comments", "Look for links in comments", |o| &mut o.comments),
    ("robots", "Read robots.txt", |o| &mut o.robots),
    ("sitemap", "Read sitemap.xml", |o| &mut o.sitemap),
    ("svn", "Look for the files of Subversion", |o| &mut o.svn),
    ("git", "Look for the files of Git", |o| &mut o.git),
    ("ds-store", "Look for .DS_Store", |o| &mut o.ds_store),
    ("odata", "Take the parameters in an OData path for such", |o| &mut o.odata),
];

pub fn last_options(settings: &Settings) -> CrawlOptions {
    serde_json::from_str(&settings.get(OPTIONS, "")).unwrap_or_default()
}

/// What the dialog holds.
pub struct Draft {
    /// Those that were sent here; without any, the user writes an address.
    starts: Vec<Start>,
    pub address: Entity<InputState>,
    pub options: CrawlOptions,
    pub depth: Entity<InputState>,
    children: Entity<InputState>,
    minutes: Entity<InputState>,
    same: Entity<ComboState>,
    pools: Vec<String>,
    pool: Entity<ComboState>,
    pub exclude: Entity<TextareaState>,
    irrelevant: Entity<TextareaState>,
}

fn number(state: &Entity<InputState>, what: &str, cx: &App) -> Result<u32, String> {
    let text = state.read(cx).value();
    text.trim().parse().map_err(|_| format!("{what} has to be a number, 0 for no limit."))
}

fn lines(state: &Entity<TextareaState>, cx: &App) -> Vec<String> {
    state.read(cx).value().lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_string).collect()
}

impl Draft {
    fn new(settings: &Settings, starts: Vec<Start>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let options = last_options(settings);
        let mut field = |text: String| cx.new(|cx| ui::field_state(&text, window, cx));
        let (depth, children, minutes) = (field(options.max_depth.to_string()), field(options.max_children.to_string()), field(options.max_minutes.to_string()));
        let mut area = |of: &[String], hint: &'static str| {
            let text = of.join("\n");
            cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6).placeholder(hint).default_value(text))
        };
        let exclude = area(&options.exclude, "Regular expressions of whole addresses, one to a line");
        let irrelevant = area(&options.irrelevant_parameters, "Names or regular expressions, one to a line");
        let pools: Vec<String> = ResourcePool::all().iter().map(|p| p.name()).collect();
        let (at, same) = (pools.iter().position(|p| *p == options.pool).unwrap_or(0), PARAMETERS.iter().position(|p| *p == options.parameters));
        Draft {
            starts,
            address: cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/")),
            depth,
            children,
            minutes,
            same: cx.new(|cx| ui::combo_state(SAME, same, window, cx)),
            pool: cx.new(|cx| ui::combo_state(pools.clone(), Some(at), window, cx)),
            pools,
            exclude,
            irrelevant,
            options,
        }
    }

    /// What was entered, or what is wrong with it.
    fn read(&self, cx: &App) -> Result<(Vec<Start>, CrawlOptions), String> {
        let starts = if self.starts.is_empty() {
            let text = self.address.read(cx).value().trim().to_string();
            let url = if split_url(&text).is_some() { text } else { format!("https://{text}") };
            let start = HttpService::parse(&url).zip(MessageEditorModel::request_for(Some(&url)));
            vec![start.ok_or("Write an address to start from, such as https://example.com/")?]
        } else {
            self.starts.clone()
        };
        let row = |state: &Entity<ComboState>| state.read(cx).selected_index(cx).map(|ix| ix.row);
        let options = CrawlOptions {
            max_depth: number(&self.depth, "The depth", cx)?,
            max_children: number(&self.children, "The number of pages in one folder", cx)?,
            max_minutes: number(&self.minutes, "The time", cx)?,
            parameters: row(&self.same).and_then(|i| PARAMETERS.get(i)).copied().unwrap_or_default(),
            pool: row(&self.pool).and_then(|i| self.pools.get(i)).cloned().unwrap_or_else(|| self.options.pool.clone()),
            exclude: lines(&self.exclude, cx),
            irrelevant_parameters: lines(&self.irrelevant, cx),
            ..self.options.clone()
        };
        Ok((starts, options))
    }
}

impl Render for Draft {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let start = match self.starts.as_slice() {
            [] => ui::field(&self.address).aria_label("Start at").into_any_element(),
            starts => {
                let line = |(service, request): &Start| div().truncate().mono_font(cx).child(ui::text(written_out(&start_of(service, request))));
                div().flex().flex_col().gap(px(2.)).children(starts.iter().map(line)).into_any_element()
            }
        };
        let short = |state: &Entity<InputState>, label: &'static str, after: &'static str| {
            let field = div().w(px(ui::em(60.))).child(ui::field(state).aria_label(label));
            div().flex().items_center().gap(px(8.)).child(field).child(div().text_color(p.muted).child(ui::text(after)))
        };
        let area = |id: &'static str, label: &'static str, state: &Entity<TextareaState>| {
            let text = Textarea::new(state).appearance(false).aria_label(label).plain_font().text_color(p.text);
            ui::tab_leaves(div()).id(id).w_full().border_1().border_color(p.border).rounded(px(RADIUS)).bg(p.field_bg).child(text)
        };
        let rows = vec![
            FormRow::new("Start at", start),
            FormRow::natural("Depth", short(&self.depth, "Depth", "links away from the start, 0 for no limit")),
            FormRow::natural("Pages", short(&self.children, "Pages", "in one folder, 0 for no limit")),
            FormRow::natural("Time", short(&self.minutes, "Time", "minutes, 0 for no limit")),
            FormRow::new("A page is known when", ui::combo(&self.same).id("crawl-same").accessibility_label("A page is known when")),
            FormRow::new("Resource pool", ui::combo(&self.pool).id("crawl-pool").accessibility_label("Resource pool")),
            FormRow::new("Leave out", area("crawl-exclude", "Leave out", &self.exclude)),
            FormRow::new("Ignore parameters", area("crawl-irrelevant", "Ignore parameters", &self.irrelevant)),
        ];
        let forms = self.options.forms;
        let ticks = TICKS.iter().map(|(id, text, of)| {
            let of = *of;
            let tick = ui::check(*id, text, *of(&mut self.options)).disabled(*id == "post-forms" && !forms);
            let tick = tick.on_change(ui::val(cx, move |v: &mut Self, on: bool, _, cx| {
                *of(&mut v.options) = on;
                cx.notify();
            }));
            div().w(relative(0.5)).when(*id == "post-forms", |d| d.pl(px(16.))).child(tick)
        });
        let ticks = div().flex().flex_wrap().children(ticks.collect::<Vec<_>>());
        div().flex().flex_col().gap(px(8.)).plain_font().text_color(p.text).child(ui::form(rows, cx)).child(ticks)
    }
}

/// Ask how to crawl from `starts`, or without any, from where. `done` gets the answer, and gives those that it could not
/// start, and why: the dialog comes back with them.
pub fn ask(
    settings: &Settings,
    starts: Vec<Start>,
    window: &mut Window,
    cx: &mut App,
    done: impl Fn(Vec<Start>, CrawlOptions, &mut Window, &mut App) -> Vec<(Start, String)> + 'static,
) -> Entity<Draft> {
    let draft = cx.new(|cx| Draft::new(settings, starts, window, cx));
    show(draft.clone(), std::rc::Rc::new(done), window, cx);
    draft
}

type Done = std::rc::Rc<dyn Fn(Vec<Start>, CrawlOptions, &mut Window, &mut App) -> Vec<(Start, String)>>;

fn show(draft: Entity<Draft>, done: Done, window: &mut Window, cx: &mut App) {
    let (body, focused) = (draft.clone(), draft.read(cx).starts.is_empty().then(|| draft.read(cx).address.clone()));
    OptionDialog::new("Crawl").width(ui::em(620.)).buttons(&["Cancel", "Start"]).primary(1).show(
        window,
        cx,
        move |_, _| body.clone().into_any_element(),
        move |answer, window, cx| {
            if answer != Some(1) {
                return;
            }
            let read = draft.read(cx).read(cx);
            let wrong = match read {
                Ok((starts, options)) => {
                    let (left, mut wrong): (Vec<_>, Vec<_>) = done(starts, options, window, cx).into_iter().unzip();
                    if left.is_empty() {
                        return;
                    }
                    draft.update(cx, |d, _| {
                        if !d.starts.is_empty() {
                            d.starts = left;
                        }
                    });
                    wrong.dedup();
                    wrong
                }
                Err(wrong) => vec![wrong],
            };
            // What was entered is there to put right.
            let (draft, done) = (draft.clone(), done.clone());
            OptionDialog::new("Crawl").kind(ui::DialogKind::Error).show(
                window,
                cx,
                move |_, _| div().flex().flex_col().children(wrong.iter().map(|line| div().child(ui::text(line.clone())))).into_any_element(),
                move |_, window, cx| show(draft.clone(), done.clone(), window, cx),
            );
        },
    );
    if let Some(focused) = focused {
        // Once the dialog has taken the focus.
        window.defer(cx, move |window, cx| focused.update(cx, |s, cx| s.focus(window, cx)));
    }
}

/// What the dialog starts with the next time.
pub fn keep(settings: &Settings, options: &CrawlOptions) {
    if let Ok(text) = serde_json::to_string(options) {
        settings.set(OPTIONS, &text);
    }
}
