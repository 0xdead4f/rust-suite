//! The HTTP history tab: the filter bar over the table and the selected entry's messages.

use std::sync::Arc;

use gpui_kit::base::{ResizableState, TestSupportExt as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{LogEntry, MessageStoreListener, ProjectOptions, ScopeListener, SuiteContext};
use rustsuite_core::proxy::{HistoryModel, HistoryPredicate, ProxyServer, ProxyTool};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::glyphs::{self, IconButton};
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::out_of_scope_banner::out_of_scope_banner;
use rustsuite_ui::table_layout_menu;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, BarPart, DialogKind};

use crate::filter_dialog::FilterDialog;
use crate::history_model::{HistorySelected, HistoryTable};
use crate::intercept_panel::findable;
use crate::settings_parts::{self, Watch};

pub const HELP_TEXT: &str = "All requests that have passed through the proxy, newest first.\nClick the filter bar to configure which items are shown.";
pub const SHOWING_ALL: &str = "Showing all items";

const OUT_OF_SCOPE_KEYS: &[&str] = &[ProjectOptions::LOG_OUT_OF_SCOPE];

enum Rows {
    Logged(Arc<LogEntry>),
    /// Notes or a highlight, set anywhere in the app.
    Marked,
    Reloaded(Vec<Arc<LogEntry>>),
}

struct Reloads(Poster<Rows>);

impl MessageStoreListener for Reloads {
    fn entry_added(&self, _: &Arc<LogEntry>) {}

    fn entry_updated(&self, _: &Arc<LogEntry>) {
        self.0.post(Rows::Marked);
    }

    fn reloaded(&self, all: &[Arc<LogEntry>]) {
        self.0.post(Rows::Reloaded(all.to_vec()));
    }
}

pub struct HistoryPanel {
    ctx: Arc<SuiteContext>,
    tool: Arc<ProxyTool>,
    model: Arc<HistoryModel>,
    table: Entity<HistoryTable>,
    pair: Entity<MessagePair>,
    divider: Entity<ResizableState>,
    url_search: Entity<InputState>,
    filter_on: bool,
    button_text: String,
    store_listener: Arc<dyn MessageStoreListener>,
    scope_listener: Arc<dyn ScopeListener>,
    _watch: Watch,
}

impl HistoryPanel {
    pub fn new(ctx: &Arc<SuiteContext>, tool: &Arc<ProxyTool>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        tool.history_filter().scope = Some(ctx.scope().clone());
        let model = Arc::new(HistoryModel::new(Some("proxy")));
        let table = cx.new(|cx| HistoryTable::new(ctx, &model, window, cx));
        let req = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::REQUEST, false, window, cx));
        let resp = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::RESPONSE, false, window, cx));
        let pair = cx.new(|cx| MessagePair::new(req, resp, cx));
        cx.subscribe(&table, |this: &mut Self, _, e: &HistorySelected, cx| this.pair.update(cx, |p, cx| p.show(e.0.as_ref(), cx))).detach();

        let rows = bridge::connect(cx, |this: &mut Self, rows: Vec<Rows>, cx| {
            for r in rows {
                match r {
                    Rows::Logged(e) => this.model.add(&e),
                    Rows::Marked => cx.notify(),
                    Rows::Reloaded(all) => this.model.reload(&all),
                }
            }
        });
        let logged = rows.clone();
        server.set_observer(Arc::new(move |e| {
            logged.post(Rows::Logged(e.clone()));
        }));
        let store_listener: Arc<dyn MessageStoreListener> = Arc::new(Reloads(rows));
        ctx.store().add_listener(store_listener.clone());

        let rescope = bridge::connect(cx, |this: &mut Self, _: Vec<()>, cx| {
            this.tool.history_filter().scope = Some(this.ctx.scope().clone());
            this.set_filter_on(this.filter_on, cx);
        });
        let (scoped, restored) = (rescope.clone(), rescope);
        let scope_listener: Arc<dyn ScopeListener> = Arc::new(move || {
            scoped.post(());
        });
        ctx.add_scope_listener(scope_listener.clone());
        tool.set_filter_restored(Some(Arc::new(move || {
            restored.post(());
        })));
        let redraw = bridge::connect(cx, |_: &mut Self, _: Vec<&'static str>, cx| cx.notify());
        let watch = settings_parts::watch(ctx.settings(), OUT_OF_SCOPE_KEYS, redraw);

        let url_search = cx.new(|cx| ui::search_state(window, cx));
        cx.subscribe(&url_search, |this: &mut Self, field, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                let text = field.read(cx).value().to_string();
                this.tool.history_filter().url_search = text;
                this.set_filter_on(true, cx);
            }
        })
        .detach();

        let mut panel = HistoryPanel {
            ctx: ctx.clone(),
            tool: tool.clone(),
            model,
            table,
            pair,
            divider: ui::divider(cx),
            url_search,
            filter_on: true,
            button_text: String::new(),
            store_listener,
            scope_listener,
            _watch: watch,
        };
        panel.set_filter_on(true, cx);
        panel
    }

    pub fn model(&self) -> &Arc<HistoryModel> {
        &self.model
    }

    pub fn pair(&self) -> &Entity<MessagePair> {
        &self.pair
    }

    pub fn button_text(&self) -> &str {
        &self.button_text
    }

    fn predicate(&self) -> HistoryPredicate {
        let tool = self.tool.clone();
        Arc::new(move |e: &LogEntry| tool.history_filter().test(e))
    }

    pub fn set_filter_on(&mut self, on: bool, cx: &mut Context<Self>) {
        self.filter_on = on;
        self.model.set_filter(on.then(|| self.predicate()));
        let summary = if on { self.tool.history_filter().summary() } else { SHOWING_ALL.to_string() };
        self.button_text = format!("Filter settings: {summary}");
        cx.notify();
    }

    pub fn open_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filter = self.tool.history_filter().clone();
        let me = cx.entity().downgrade();
        FilterDialog::open(
            "HTTP history filter",
            &filter,
            false,
            move |f, _, cx| {
                let _ = me.update(cx, |this, cx| {
                    *this.tool.history_filter() = f;
                    this.set_filter_on(true, cx);
                });
            },
            window,
            cx,
        );
    }

    fn filter_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let clamp = (ui::font_growth() > 0).then(|| px(ui::tall(22.)));
        let button = ui::filter_button("history-filter", self.button_text.clone()).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_filter(window, cx)));
        let search = div().id("history-url-search").w_full().map(|d| ui::tooltip(d, "Quick search of the URL only")).child(ui::search_field(&self.url_search)).test_support();
        let me = cx.entity().downgrade();
        let switch = ui::switch_box("history-filter-on-switch", "Filter on", self.filter_on).on_change(move |on, _, cx| {
            let _ = me.update(cx, |this, cx| this.set_filter_on(on, cx));
        });
        let filter_on = div()
            .id("history-filter-on")
            .flex()
            .items_center()
            .map(|d| ui::tooltip(d, "Apply the filter settings to the history"))
            .when_some(clamp, |d, h| d.max_h(h))
            .child(switch);
        let help = glyphs::button("history-help", glyphs::help(17., p.text), "About the history", |window, cx| {
            ui::message_dialog(window, cx, DialogKind::Info, "HTTP history", HELP_TEXT)
        })
        .when_some(clamp, |b, h| b.max_h(h));
        let state = self.table.read(cx).table().clone();
        let kebab = IconButton::new("history-layout", glyphs::kebab(glyphs::SIZE, p.text))
            .tip("Table layout")
            .when_some(clamp, |b, h| b.max_h(h))
            .dropdown_menu(move |menu, window, cx| table_layout_menu::build(menu, &state, window, cx));
        ui::filter_bar(
            button,
            vec![
                BarPart::Field(search.into_any_element()),
                BarPart::Check(filter_on.into_any_element()),
                BarPart::Button(findable("history-about", help).into_any_element()),
                BarPart::Button(kebab.into_any_element()),
            ],
        )
    }
}

impl Drop for HistoryPanel {
    fn drop(&mut self) {
        self.ctx.store().remove_listener(&self.store_listener);
        self.ctx.remove_scope_listener(&self.scope_listener);
    }
}

impl Render for HistoryPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let banner = out_of_scope_banner("history-out-of-scope", &self.ctx, window, cx);
        let weight = if ui::font_growth() > 0 { 0.3146 } else { 0.3125 };
        let split = ui::split(&self.divider, Axis::Vertical, weight, self.table.clone(), self.pair.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(palette().bg)
            .child(div().flex_none().flex().flex_col().children(banner).child(self.filter_bar(cx)))
            .child(div().flex_1().min_h_0().child(split))
    }
}
