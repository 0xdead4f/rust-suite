//! The filter settings of a history or site map table.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use rustsuite_core::core::Bytes;
use rustsuite_core::proxy::HistoryFilter;
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::{check_icon, palette};
use rustsuite_ui::ui::{self, UiFont as _};

type OnApply = Rc<dyn Fn(HistoryFilter, &mut Window, &mut App)>;

type Field = fn(&mut HistoryFilter) -> &mut bool;

const MIME: [(&str, Field); 8] = [
    ("HTML", |f| &mut f.show_html),
    ("Other text", |f| &mut f.show_other_text),
    ("Script", |f| &mut f.show_script),
    ("Images", |f| &mut f.show_images),
    ("XML", |f| &mut f.show_xml),
    ("JSON", |f| &mut f.show_json),
    ("CSS", |f| &mut f.show_css),
    ("Other binary", |f| &mut f.show_other_binary),
];

const STATUS: [(&str, Field); 4] =
    [("2xx  [success]", |f| &mut f.show2xx), ("3xx  [redirection]", |f| &mut f.show3xx), ("4xx  [request error]", |f| &mut f.show4xx), ("5xx  [server error]", |f| &mut f.show5xx)];

const ANNOTATION: [(&str, Field); 2] = [("Show only items with notes", |f| &mut f.notes_only), ("Show only highlighted items", |f| &mut f.highlighted_only)];

const SEARCH: [(&str, Field); 3] = [("Regex", |f| &mut f.search_regex), ("Case sensitive", |f| &mut f.search_case_sensitive), ("Negative search", |f| &mut f.search_negative)];

/// The checks that stand as the labels of the extension fields.
const EXT_LABELS: [&str; 2] = ["Show only:", "Hide:"];

const SECTION_SIDES: f32 = 22.0;

const CELL_GAP: f32 = 12.0;

fn request_boxes(site_map: bool) -> Vec<(&'static str, Field)> {
    let mut v: Vec<(&'static str, Field)> = vec![
        ("Show only in-scope items", |f| &mut f.in_scope_only),
        (if site_map { "Show only requested items" } else { "Hide items without responses" }, |f| &mut f.hide_without_responses),
        ("Show only parameterised requests", |f| &mut f.parameterised_only),
    ];
    if site_map {
        v.push(("Hide not-found items", |f| &mut f.hide_not_found));
    }
    v
}

fn check_width(text: &str, cx: &App) -> f32 {
    check_icon::size() + 4.0 + ui::text_width(&ui::sentence(text), ui::font_size(), false, cx).ceil()
}

fn widest<'a>(labels: impl IntoIterator<Item = &'a str>, cx: &App) -> f32 {
    labels.into_iter().map(|l| check_width(l, cx)).fold(0.0, f32::max)
}

fn section(title: &str, body: impl IntoElement) -> Div {
    let (p, fh) = (palette(), ui::font_height());
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_none()
        .pt(px(fh + 2.0 + 4.0))
        .pl(px(SECTION_SIDES / 2.0))
        .pr(px(SECTION_SIDES / 2.0))
        .pb(px(SECTION_SIDES / 2.0))
        .child(div().absolute().left(px(2.)).right(px(2.)).top(px((fh / 2.0).floor())).bottom(px(2.)).border_1().border_color(p.surface_2))
        .child(div().absolute().left(px(6.)).top_0().px(px(2.)).bg(p.bg).plain_font().line_height(px(fh)).whitespace_nowrap().text_color(p.text).child(ui::text(title.to_string())))
        .child(div().flex_1().flex().flex_col().child(body))
}

fn stack(parts: Vec<AnyElement>) -> Div {
    div().flex().flex_col().items_start().children(parts)
}

fn two(parts: Vec<AnyElement>) -> Div {
    div().grid().grid_cols(2).gap_x(px(10.)).children(parts)
}

fn row(parts: Vec<AnyElement>) -> Div {
    div().flex().pl(px(4.)).gap(px(4.)).children(parts)
}

pub struct FilterDialog {
    /// The filter as last applied: Show all starts from it.
    live: HistoryFilter,
    opened: HistoryFilter,
    /// The tick boxes as they stand; the text fields keep their own text.
    controls: HistoryFilter,
    ext_only: Entity<InputState>,
    ext_hide: Entity<InputState>,
    term: Entity<InputState>,
    site_map: bool,
    on_apply: OnApply,
    focus: FocusHandle,
    /// Set by Apply & close, so a second Enter in the same frame does nothing.
    closed: bool,
}

impl FilterDialog {
    /// `site_map` offers the two site map boxes and speaks of requested items. `on_apply` is told the
    /// edited filter each time it is applied.
    pub fn open(
        title: &str,
        filter: &HistoryFilter,
        site_map: bool,
        on_apply: impl Fn(HistoryFilter, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<FilterDialog> {
        let view = cx.new(|cx| FilterDialog::new(filter, site_map, Rc::new(on_apply), window, cx));
        let width = view.read(cx).width(cx);
        let (v, title) = (view.clone(), SharedString::from(title.to_string()));
        window.open_dialog(cx, move |dialog, _, _| {
            dialog
                .title(ui::text(title.clone()))
                .centered()
                .w(px(width))
                .bg(palette().bg)
                .pl(px(12.))
                .pr(px(6.))
                .pb(px(6.))
                .keyboard(false)
                .overlay_closable(false)
                .child(v.clone())
        });
        // Focused while the dialog opens, so that it does not hand the focus to its first field.
        let focus = view.read(cx).focus.clone();
        focus.focus(window, cx);
        view
    }

    fn new(filter: &HistoryFilter, site_map: bool, on_apply: OnApply, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut field = |text: &str| {
            let state = cx.new(|cx| ui::field_state(text, window, cx));
            cx.subscribe_in(&state, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.apply_and_close(window, cx);
                }
            })
            .detach();
            state
        };
        let (ext_only, ext_hide, term) = (field(&filter.ext_show_only), field(&filter.ext_hide), field(&filter.search_term));
        FilterDialog {
            live: filter.clone(),
            opened: filter.clone(),
            controls: filter.clone(),
            ext_only,
            ext_hide,
            term,
            site_map,
            on_apply,
            focus: cx.focus_handle(),
            closed: false,
        }
    }

    pub fn edited(&self, cx: &App) -> HistoryFilter {
        let mut f = self.controls.clone();
        f.ext_show_only = Bytes::trim(&self.ext_only.read(cx).value()).to_string();
        f.ext_hide = Bytes::trim(&self.ext_hide.read(cx).value()).to_string();
        f.search_term = self.term.read(cx).value().to_string();
        f
    }

    fn commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.live = self.edited(cx);
        (self.on_apply)(self.live.clone(), window, cx);
    }

    fn apply_and_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.closed, true) {
            return;
        }
        self.commit(window, cx);
        window.close_dialog(cx);
    }

    fn load(&mut self, o: &HistoryFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.controls = o.clone();
        for (state, text) in [(&self.ext_only, &o.ext_show_only), (&self.ext_hide, &o.ext_hide), (&self.term, &o.search_term)] {
            state.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
        }
        cx.notify();
    }

    fn show_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut cleared = self.live.clone();
        cleared.show_all();
        self.load(&cleared, window, cx);
    }

    fn hide_all(&mut self, cx: &mut Context<Self>) {
        for (_, field) in MIME {
            *field(&mut self.controls) = false;
        }
        cx.notify();
    }

    fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.opened.clone();
        self.load(&opened, window, cx);
    }

    fn columns(&self, cx: &App) -> Vec<f32> {
        let sec = |body: f32, title: &str| (body + SECTION_SIDES).max(ui::text_width(title, ui::font_size(), false, cx).ceil() + 16.0);
        let two_w = |labels: Vec<&str>| 2.0 * widest(labels, cx) + 10.0;
        let field = ui::columns_width(ui::FIELD_COLUMNS, cx);
        let request = sec(widest(request_boxes(self.site_map).iter().map(|(l, _)| *l), cx), "Filter by request type");
        let search_rows = (4.0 + check_width(SEARCH[0].0, cx) + 4.0).max(4.0 + check_width(SEARCH[1].0, cx) + 4.0 + check_width(SEARCH[2].0, cx) + 4.0);
        let search = sec(field.max(search_rows), "Filter by search term");
        let mime = sec(two_w(MIME.iter().map(|(l, _)| *l).collect()), "Filter by MIME type");
        let ext = sec(widest(EXT_LABELS, cx) + 5.0 + field, "Filter by file extension");
        let status = sec(widest(STATUS.iter().map(|(l, _)| *l), cx), "Filter by status code");
        let annotation = sec(widest(ANNOTATION.iter().map(|(l, _)| *l), cx), "Filter by annotation");
        let mut cols = vec![request.max(search), mime.max(ext), if self.site_map { status } else { status.max(annotation) }];
        if self.site_map {
            cols.push(sec(widest(["Hide empty folders"], cx), "Folders"));
        }
        cols
    }

    fn width(&self, cx: &App) -> f32 {
        let grid: f32 = self.columns(cx).iter().map(|w| w + CELL_GAP).sum::<f32>() + 24.0;
        let buttons: f32 = self.buttons(cx).iter().map(|b| b.natural_width(cx)).sum::<f32>() + 16.0 + 6.0 * 8.0;
        grid.max(buttons) + 2.0
    }

    fn buttons(&self, _: &App) -> [FlatButton; 6] {
        [
            ui::button_tip("filter-show-all", "Show all", "Show all items and clear all filters"),
            ui::button_tip("filter-hide-all", "Hide all", "Hide all content types"),
            ui::button_tip("filter-revert", "Revert changes", "Restore the settings in effect when the dialog opened"),
            ui::button("filter-cancel", "Cancel"),
            ui::button("filter-apply", "Apply"),
            ui::primary_button("filter-apply-close", "Apply & close", Some("Apply the filter and close")),
        ]
    }

    fn tick(&mut self, text: &'static str, field: Field, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        ui::check(SharedString::from(text), text, *field(&mut self.controls))
            .on_change(move |on, _, cx| {
                let _ = me.update(cx, |d, cx| {
                    *field(&mut d.controls) = on;
                    cx.notify();
                });
            })
            .into_any_element()
    }
}

impl Render for FilterDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cols = self.columns(cx);
        let cell = |i: usize, e: Div| e.w(px(cols[i]));
        let span = |from: usize, to: usize, e: Div| e.w(px(cols[from..=to].iter().sum::<f32>() + CELL_GAP * (to - from) as f32));

        let request = request_boxes(self.site_map).into_iter().map(|(l, f)| self.tick(l, f, cx)).collect();
        let mime = MIME.iter().map(|&(l, f)| self.tick(l, f, cx)).collect();
        let status = STATUS.iter().map(|&(l, f)| self.tick(l, f, cx)).collect();
        let mut top = vec![
            cell(0, section("Filter by request type", stack(request))),
            cell(1, section("Filter by MIME type", two(mime))),
            cell(2, section("Filter by status code", stack(status))),
        ];
        if self.site_map {
            top.push(cell(3, section("Folders", stack(vec![self.tick("Hide empty folders", |f| &mut f.hide_empty_folders, cx)]))));
        }

        let [regex, case, negative] = SEARCH.map(|(l, f)| self.tick(l, f, cx));
        let search = stack(vec![ui::field(&self.term).id("filter-term").into_any_element(), row(vec![regex]).into_any_element(), row(vec![case, negative]).into_any_element()])
            .items_stretch();
        let label_w = widest(EXT_LABELS, cx);
        let ext_rows = [
            (self.tick(EXT_LABELS[0], |f| &mut f.ext_show_only_on, cx), self.ext_only.clone(), "filter-ext-only"),
            (self.tick(EXT_LABELS[1], |f| &mut f.ext_hide_on, cx), self.ext_hide.clone(), "filter-ext-hide"),
        ];
        // The rows sit in the middle of a taller cell.
        let ext = div().flex_1().flex().flex_col().justify_center().children(ext_rows.into_iter().map(|(check, state, id)| {
            div()
                .flex()
                .items_center()
                .w_full()
                .pb(px(5.))
                .child(div().flex_none().w(px(label_w)).mr(px(5.)).child(check))
                .child(div().flex_1().min_w_0().child(ui::field(&state).id(id)))
        }));
        let annotation = stack(ANNOTATION.iter().map(|&(l, f)| self.tick(l, f, cx)).collect());
        let bottom = vec![
            cell(0, section("Filter by search term", search)),
            cell(1, section("Filter by file extension", ext)),
            if self.site_map { span(2, 3, section("Filter by annotation", annotation)) } else { cell(2, section("Filter by annotation", annotation)) },
        ];

        let [show_all, hide_all, revert, cancel, apply, apply_close] = self.buttons(cx);
        let buttons = div()
            .flex()
            .justify_end()
            .items_center()
            .gap(px(6.))
            .pt(px(6.))
            .child(show_all.on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.show_all(window, cx))))
            .child(hide_all.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.hide_all(cx))))
            .child(revert.on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.revert(window, cx))))
            .child(div().flex_none().w(px(16.)))
            .child(cancel.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.closed = true;
                window.close_dialog(cx);
            })))
            .child(apply.on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.commit(window, cx))))
            .child(apply_close.on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.apply_and_close(window, cx))));

        div()
            .id("filter-dialog")
            .test_support()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" {
                    this.apply_and_close(window, cx);
                }
            }))
            .flex()
            .flex_col()
            .plain_font()
            .text_color(palette().text)
            // In a window narrower than the grid, the rest is reached by scrolling sideways.
            .child(
                div()
                    .id("filter-grid")
                    .overflow_x_scroll()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .pt(px(4.))
                    .pr(px(18.))
                    .pb(px(6.))
                    .child(div().flex().items_stretch().gap(px(CELL_GAP)).children(top))
                    .child(div().flex().items_stretch().gap(px(CELL_GAP)).children(bottom)),
            )
            .child(buttons)
    }
}
