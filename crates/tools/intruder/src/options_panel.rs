//! An attack's Settings pane.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{TableEvent, TableState};
use gpui_kit::*;
use rustsuite_core::core::{Bytes, Settings};
use rustsuite_core::intruder::{self as model, Config, Extract, Options, ResponseGrep};
use rustsuite_ui::glyphs;
use rustsuite_ui::options_page::{self, Build, OptionsPage, Part, build};
use rustsuite_ui::sections::{self, MARGIN};
use rustsuite_ui::small_switch::small_switch;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, FormRow, OptionDialog, UiFont as _, act};

use crate::Changed;
use crate::expression_list::ExpressionList;
use crate::util::{self, Lines};

type M = model::OptionsPanel;

fn defaults() -> M {
    M::new()
}

pub struct OptionsPanel {
    model: Rc<RefCell<M>>,
    page: OptionsPage,
    retries: Entity<InputState>,
    retry_pause: Entity<InputState>,
    extract_max: Entity<InputState>,
    pause_list: Entity<ExpressionList>,
    grep_list: Entity<ExpressionList>,
    extracts: Entity<TableState<Lines>>,
}

impl OptionsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = Rc::new(RefCell::new(defaults()));
        let field = |text: &str, set: fn(&mut M, String), window: &mut Window, cx: &mut Context<Self>| {
            let f = cx.new(|cx| ui::field_state(text, window, cx));
            let m = model.clone();
            cx.subscribe(&f, move |_, f, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    set(&mut m.borrow_mut(), f.read(cx).value().to_string());
                    cx.notify();
                }
            })
            .detach();
            f
        };
        let d = defaults();
        let retries = field(&d.retries, |m, s| m.retries = s, window, cx);
        let retry_pause = field(&d.retry_pause, |m, s| m.retry_pause = s, window, cx);
        let extract_max = field(&d.extract_max, |m, s| m.extract_max = s, window, cx);
        let list = |items: &[&str], set: fn(&mut M, Vec<String>), window: &mut Window, cx: &mut Context<Self>| {
            let l = cx.new(|cx| ExpressionList::new(items, window, cx));
            let m = model.clone();
            cx.subscribe(&l, move |_, l, _: &Changed, cx| {
                set(&mut m.borrow_mut(), l.read(cx).items(cx));
                cx.notify();
            })
            .detach();
            l
        };
        let pause_list = list(&[], |m, v| m.pause_list = v, window, cx);
        let grep_list = list(&model::DEFAULT_GREP, |m, v| m.grep_list = v, window, cx);
        let extracts = cx.new(|cx| TableState::new(Lines::new("extract", "Extract", 200., cx), window, cx));
        util::follow_selection(&extracts, cx);
        cx.subscribe_in(&extracts, window, |v: &mut Self, _, e: &TableEvent, window, cx| {
            if let TableEvent::DoubleClickedRow(row) = e {
                v.edit_extract(Some(*row), window, cx);
            }
        })
        .detach();
        let mut v = OptionsPanel { model, page: OptionsPage::new("intruder-options"), retries, retry_pause, extract_max, pause_list, grep_list, extracts };
        v.build_page(cx);
        v
    }

    pub fn apply_defaults(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        self.model.borrow_mut().apply_defaults(settings);
        cx.notify();
    }

    pub fn follow_redirects(&self) -> bool {
        self.model.borrow().follow_redirects()
    }

    pub fn prefers_http2(&self, project: Option<&Settings>) -> bool {
        self.model.borrow().prefers_http2(project)
    }

    pub fn engine_options(&self) -> Options {
        self.model.borrow().engine_options()
    }

    pub fn response_grep(&self) -> ResponseGrep {
        self.model.borrow().response_grep()
    }

    pub fn grep_expressions(&self) -> Vec<String> {
        self.model.borrow().grep_expressions()
    }

    pub fn capture(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        model::options_config(&mut self.model.borrow_mut(), &mut Config::Out(&mut m));
        m
    }

    pub fn apply(&mut self, m: &BTreeMap<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        model::options_config(&mut self.model.borrow_mut(), &mut Config::In(m));
        self.show_fields(window, cx);
    }

    fn show_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (texts, pause, grep) = {
            let m = self.model.borrow();
            ([m.retries.clone(), m.retry_pause.clone(), m.extract_max.clone()], m.pause_list.clone(), m.grep_list.clone())
        };
        for (f, text) in [&self.retries, &self.retry_pause, &self.extract_max].into_iter().zip(texts) {
            if f.read(cx).value() != text {
                f.update(cx, |f, cx| f.set_value(text, window, cx));
            }
        }
        self.pause_list.update(cx, |l, cx| l.set(pause, cx));
        self.grep_list.update(cx, |l, cx| l.set(grep, cx));
        self.refresh_extracts(cx);
        cx.notify();
    }

    fn refresh_extracts(&mut self, cx: &mut Context<Self>) {
        let rows: Vec<String> = self.model.borrow().extracts.iter().map(model::extract_row).collect();
        self.extracts.update(cx, |t, _| t.delegate_mut().rows = rows);
        util::select(&self.extracts, None, cx);
    }

    fn selected_extract(&self, cx: &App) -> Option<usize> {
        self.extracts.read(cx).delegate().selected
    }

    fn move_extract(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(row) = self.selected_extract(cx) else { return };
        let len = self.model.borrow().extracts.len();
        let Some(to) = row.checked_add_signed(delta).filter(|&to| to < len) else { return };
        self.model.borrow_mut().extracts.swap(row, to);
        self.refresh_extracts(cx);
        util::select(&self.extracts, Some(to), cx);
    }

    /// Adds a rule (`None`) or edits the one at `row`.
    pub fn edit_extract(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let cur = match row {
            Some(r) => match self.model.borrow().extracts.get(r) {
                Some(x) => Some(x.clone()),
                None => return,
            },
            None => None,
        };
        let cur = cur.unwrap_or_default();
        let text = |s: &str, window: &mut Window, cx: &mut Context<Self>| cx.new(|cx| ui::field_state(s, window, cx));
        let (name, start, end, regex) = (text(&cur.name, window, cx), text(&cur.start_after, window, cx), text(&cur.end_at, window, cx), text(&cur.regex, window, cx));
        let (cs, no_headers) = (Rc::new(Cell::new(cur.case_sensitive)), Rc::new(Cell::new(cur.exclude_headers)));
        let body = {
            let (name, start, end, regex, cs, no_headers) = (name.clone(), start.clone(), end.clone(), regex.clone(), cs.clone(), no_headers.clone());
            move |_: &mut Window, cx: &mut App| {
                let tick = |id: &'static str, label: &'static str, on: &Rc<Cell<bool>>| {
                    let on = on.clone();
                    ui::check(id, label, on.get()).on_change(move |v, window, _| {
                        on.set(v);
                        window.refresh();
                    })
                };
                ui::vbox([
                    ui::note(
                        "Specify the expression that precedes the value and the delimiter that terminates it, or a regex whose first capture group is the value. Without an end delimiter, the value extends to the end of the line.",
                        cx,
                    )
                    .into_any_element(),
                    ui::form(
                        vec![
                            FormRow::new("column name:", ui::field(&name)),
                            FormRow::new("start after expression:", ui::field(&start)),
                            FormRow::new("end at delimiter:", ui::field(&end)),
                            FormRow::new("or extract by regex:", ui::field(&regex)),
                        ],
                        cx,
                    )
                    .into_any_element(),
                    tick("extract-case", "case sensitive match", &cs).into_any_element(),
                    tick("extract-headers", "exclude HTTP headers", &no_headers).into_any_element(),
                ])
                .w_full()
                .into_any_element()
            }
        };
        let me = cx.entity().downgrade();
        OptionDialog::new("Define extract grep item").buttons(&["OK", "Cancel"]).show(window, cx, body, move |answer, _, cx| {
            if answer != Some(0) {
                return;
            }
            let value = |f: &Entity<InputState>| f.read(cx).value().to_string();
            let (n, s, e, r) = (value(&name), value(&start), value(&end), value(&regex));
            if s.is_empty() && r.is_empty() {
                return;
            }
            let _ = me.update(cx, |v, cx| {
                {
                    let mut m = v.model.borrow_mut();
                    let x = Extract::new(Bytes::trim(&n).to_string(), s, e, r, cs.get(), no_headers.get(), m.extract_limit());
                    match row {
                        Some(i) if i < m.extracts.len() => m.extracts[i] = x,
                        _ => m.extracts.push(x),
                    }
                    // A rule just written is meant to be used.
                    m.extract_on = true;
                }
                v.refresh_extracts(cx);
                cx.notify();
            });
        });
    }

    fn tick(&self, id: &'static str, label: &'static str, field: fn(&mut M) -> &mut bool, enabled: fn(&M) -> bool, cx: &Context<Self>) -> Build {
        let (model, me) = (self.model.clone(), cx.entity().downgrade());
        build(move |_, _| {
            let on = *field(&mut model.borrow_mut());
            let usable = enabled(&model.borrow());
            let (model, me) = (model.clone(), me.clone());
            ui::check(id, label, on).disabled(!usable).on_change(move |on, _, cx| {
                *field(&mut model.borrow_mut()) = on;
                let _ = me.update(cx, |_, cx| cx.notify());
            })
        })
    }

    fn radio(&self, id: impl Into<ElementId>, label: &'static str, chosen: impl Fn(&M) -> bool + 'static, choose: impl Fn(&mut M) + 'static, cx: &Context<Self>) -> Build {
        let (model, me, id) = (self.model.clone(), cx.entity().downgrade(), id.into());
        let choose = Rc::new(choose);
        build(move |_, _| {
            let on = chosen(&model.borrow());
            let (model, me, choose) = (model.clone(), me.clone(), choose.clone());
            ui::radio(id.clone(), label, on).on_change(move |_, _, cx| {
                choose(&mut model.borrow_mut());
                let _ = me.update(cx, |_, cx| cx.notify());
            })
        })
    }

    fn restore(&self, n: usize, f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static, cx: &Context<Self>) -> Build {
        let action = Rc::new(act(cx, f));
        build(move |_, _| {
            let action = action.clone();
            glyphs::button(("restore", n), glyphs::restore(21., palette().text), "Restore this section's defaults", move |window, cx| action(window, cx))
                .pt(px(6.))
                .pb(px(0.))
                .pl(px(0.))
                .pr(px(0.))
                .items_start()
        })
    }

    fn build_page(&mut self, cx: &Context<Self>) {
        let mut page = OptionsPage::new("intruder-options");
        let toggle = |b: Build| Part::Toggle(b);
        let always = |_: &M| true;

        let save = self.tick("save-to-project", "Save attack to project file", |m| &mut m.save_to_project, always, cx);
        let mark = self.restore(0, |v, _, _| v.model.borrow_mut().save_to_project = false, cx);
        page.add_section(build(move |window, cx| {
            sections::section(
                "Save attack",
                Some("Use this setting to save the attack with the project when it finishes. A saved attack is stored in a folder alongside the project file and can be reopened from Intruder > Open saved attack."),
            )
            .padding(11., MARGIN, 20., MARGIN)
            .second(mark(window, cx))
            .child(div().flex().flex_none().items_center().h(px(ui::tall(20.))).pl(px(2.)).child(save(window, cx)))
        }));

        let mark = self.restore(
            1,
            |v, _, _| {
                let mut m = v.model.borrow_mut();
                m.update_content_length = true;
                m.set_connection_header = true;
            },
            cx,
        );
        page.section_full(
            "Request headers",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings control whether Intruder updates the configured request headers during attacks."),
                toggle(self.tick("content-length", "update Content-Length header", |m| &mut m.update_content_length, always, cx)),
                toggle(self.tick("connection-header", "Set Connection header", |m| &mut m.set_connection_header, always, cx)),
            ],
        );

        let mark = self.restore(
            2,
            |v, window, cx| {
                let d = defaults();
                {
                    let mut m = v.model.borrow_mut();
                    m.retries = d.retries;
                    m.retry_pause = d.retry_pause;
                }
                v.show_fields(window, cx);
            },
            cx,
        );
        let (retries, retry_pause) = (self.retries.clone(), self.retry_pause.clone());
        page.section_full(
            "Error handling",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings control how Intruder handles network errors during the attack."),
                options_page::field_row("Number of retries on network failure:", build(move |_, cx| ui::short_field(&retries, cx)), None),
                options_page::field_row("Pause before retry (milliseconds):", build(move |_, cx| ui::short_field(&retry_pause, cx)), None),
            ],
        );

        let mark = self.restore(
            3,
            |v, _, _| {
                let mut m = v.model.borrow_mut();
                m.store_requests = true;
                m.store_responses = true;
                m.store_full_payloads = false;
                m.baseline_request = true;
                m.dos_mode = false;
            },
            cx,
        );
        page.section_full(
            "Attack results",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings control what information is captured in attack results."),
                toggle(self.tick("store-requests", "store requests", |m| &mut m.store_requests, always, cx)),
                toggle(self.tick("store-responses", "store responses", |m| &mut m.store_responses, always, cx)),
                toggle(self.tick("baseline", "make unmodified baseline request", |m| &mut m.baseline_request, always, cx)),
                toggle(self.tick("dos-mode", "use denial-of-service mode (no results)", |m| &mut m.dos_mode, always, cx)),
                toggle(self.tick("full-payloads", "Store full payloads", |m| &mut m.store_full_payloads, always, cx)),
            ],
        );

        let mark = self.restore(
            4,
            |v, window, cx| {
                {
                    let mut m = v.model.borrow_mut();
                    m.auto_pause = false;
                    m.pause_appears = true;
                    m.pause_list.clear();
                    m.pause_regex = false;
                    m.pause_case = false;
                }
                v.show_fields(window, cx);
            },
            cx,
        );
        let appears = self.radio("pause-appears", "Pause if an expression in the list appears in a response", |m| m.pause_appears, |m| m.pause_appears = true, cx);
        let missing = self.radio("pause-missing", "Pause if an expression in the list is missing from a response", |m| !m.pause_appears, |m| m.pause_appears = false, cx);
        let options = build(move |window, cx| {
            div().flex().w_full().gap(px(22.)).child(ui::label("Options:").flex_none().pt(px(3.))).child(stack(vec![appears(window, cx), missing(window, cx)]))
        });
        let pause_simple = self.radio("pause-simple", "Simple string", |m| !m.pause_regex, |m| m.pause_regex = false, cx);
        let pause_regex = self.radio("pause-regex", "Regex", |m| m.pause_regex, |m| m.pause_regex = true, cx);
        let pause_list = self.pause_list.clone();
        page.section_full(
            "Auto-pause attack",
            None,
            Some(mark),
            None,
            vec![
                Part::text("Use this setting to automatically pause the attack when a specified expression appears or is missing in a response."),
                toggle(self.tick("auto-pause", "enable auto-pause", |m| &mut m.auto_pause, always, cx)),
                Part::Gap(5.),
                Part::Element(options),
                Part::Gap(5.),
                Part::Element(build(move |_, _| div().w_full().child(pause_list.clone()))),
                Part::Gap(10.),
                Part::Element(beside("Match type:", vec![pause_simple, pause_regex])),
                Part::Gap(5.),
                toggle(self.tick("pause-case", "Case-sensitive match", |m| &mut m.pause_case, always, cx)),
            ],
        );

        let mark = self.restore(
            5,
            |v, window, cx| {
                let d = defaults();
                {
                    let mut m = v.model.borrow_mut();
                    m.flag_matches = false;
                    m.grep_list = d.grep_list;
                    m.match_regex = false;
                    m.match_case = false;
                    m.match_no_headers = true;
                }
                v.show_fields(window, cx);
            },
            cx,
        );
        let match_simple = self.radio("match-simple", "Simple string", |m| !m.match_regex, |m| m.match_regex = false, cx);
        let match_regex = self.radio("match-regex", "Regex", |m| m.match_regex, |m| m.match_regex = true, cx);
        let grep_list = self.grep_list.clone();
        page.section_full(
            "Grep - Match",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings can be used to flag result items containing specified expressions."),
                toggle(self.tick("flag-matches", "Flag responses matching these expressions:", |m| &mut m.flag_matches, always, cx)),
                Part::Gap(5.),
                Part::Element(build(move |_, _| div().w_full().child(grep_list.clone()))),
                Part::Gap(10.),
                Part::Element(beside("Match type:", vec![match_simple, match_regex])),
                Part::Gap(5.),
                toggle(self.tick("match-case", "case sensitive match", |m| &mut m.match_case, always, cx)),
                toggle(self.tick("match-no-headers", "exclude HTTP headers", |m| &mut m.match_no_headers, always, cx)),
            ],
        );

        let mark = self.restore(
            6,
            |v, window, cx| {
                {
                    let mut m = v.model.borrow_mut();
                    m.extract_on = false;
                    m.extracts.clear();
                    m.extract_max = defaults().extract_max;
                }
                v.show_fields(window, cx);
            },
            cx,
        );
        let me = cx.entity().downgrade();
        let (extracts, extract_max) = (self.extracts.clone(), self.extract_max.clone());
        let extract_panel = build(move |_, cx| {
            let on = |f: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                let me = me.clone();
                move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                    let _ = me.update(cx, |v, cx| f(v, window, cx));
                }
            };
            let buttons = vec![
                ui::button("extract-add", "Add").on_click(on(|v, window, cx| v.edit_extract(None, window, cx))),
                ui::button("extract-edit", "Edit").on_click(on(|v, window, cx| {
                    if let Some(row) = v.selected_extract(cx) {
                        v.edit_extract(Some(row), window, cx);
                    }
                })),
                ui::button("extract-remove", "Remove").on_click(on(|v, _, cx| {
                    if let Some(row) = v.selected_extract(cx) {
                        v.model.borrow_mut().extracts.remove(row);
                    }
                    v.refresh_extracts(cx);
                })),
                ui::button("extract-duplicate", "Duplicate").on_click(on(|v, _, cx| {
                    let Some(r) = v.selected_extract(cx) else { return };
                    let copy = v.model.borrow().extracts.get(r).cloned();
                    if let Some(x) = copy {
                        v.model.borrow_mut().extracts.insert(r + 1, x);
                        v.refresh_extracts(cx);
                        util::select(&v.extracts, Some(r + 1), cx);
                    }
                })),
                ui::button("extract-up", "Up").on_click(on(|v, _, cx| v.move_extract(-1, cx))),
                ui::button("extract-down", "Down").on_click(on(|v, _, cx| v.move_extract(1, cx))),
                ui::button("extract-clear", "Clear").on_click(on(|v, _, cx| {
                    v.model.borrow_mut().extracts.clear();
                    v.refresh_extracts(cx);
                })),
            ];
            let (column, _) = util::button_column(buttons, cx);
            div().flex().w_full().gap(px(5.)).child(column).child(div().flex_1().min_w(px(200.)).h(px(110.)).child(util::fitted_table(&extracts, false).size_full()))
        });
        page.section_full(
            "Grep - Extract",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings can be used to extract useful information from responses into the attack results table."),
                toggle(self.tick("extract-on", "Extract the following items from responses:", |m| &mut m.extract_on, always, cx)),
                Part::Gap(5.),
                Part::Element(extract_panel),
                Part::Gap(5.),
                options_page::field_row("Maximum capture length:", build(move |_, cx| ui::short_field(&extract_max, cx)), None),
            ],
        );

        let mark = self.restore(
            7,
            |v, _, _| {
                let mut m = v.model.borrow_mut();
                m.payload_grep = false;
                m.payload_case = false;
                m.payload_no_headers = false;
                m.payload_pre_encoded = true;
            },
            cx,
        );
        let grep_on = |m: &M| m.payload_grep;
        page.section_full(
            "Grep - Payloads",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings can be used to flag result items containing reflections of the submitted payload."),
                toggle(self.tick("payload-grep", "search responses for payload strings", |m| &mut m.payload_grep, always, cx)),
                Part::Element(beside_row(self.tick("payload-case", "case sensitive match", |m| &mut m.payload_case, grep_on, cx), 17.)),
                Part::Element(beside_row(self.tick("payload-no-headers", "exclude HTTP headers", |m| &mut m.payload_no_headers, grep_on, cx), 17.)),
                Part::Element(beside_row(self.tick("payload-pre-encoded", "Match against pre-URL-encoded payloads", |m| &mut m.payload_pre_encoded, grep_on, cx), 17.)),
            ],
        );

        let mark = self.restore(
            8,
            |v, _, _| {
                let mut m = v.model.borrow_mut();
                m.follow = 0;
                m.redirect_cookies = false;
            },
            cx,
        );
        let follow: Vec<Build> = ["Never", "On-site only", "In-scope only", "Always"]
            .into_iter()
            .enumerate()
            .map(|(i, label)| self.radio(("follow", i), label, move |m| m.follow == i, move |m| m.follow = i, cx))
            .collect();
        page.section_full(
            "Redirections",
            None,
            Some(mark),
            None,
            vec![
                Part::text("These settings control how Intruder handles redirections when performing attacks."),
                Part::Element(beside("Follow redirections:", follow)),
                toggle(self.tick("redirect-cookies", "Process cookies in redirections", |m| &mut m.redirect_cookies, always, cx)),
            ],
        );

        let mark = self.restore(
            9,
            |v, _, _| {
                let mut m = v.model.borrow_mut();
                m.h1_override = true;
                m.h1_reuse = true;
            },
            cx,
        );
        page.section_full(
            "HTTP/1 connection reuse",
            None,
            Some(mark),
            None,
            vec![
                Part::text("Use this setting to control whether Intruder reuses the same connection for multiple HTTP/1 requests during this attack. This can increase the speed of the attack."),
                Part::Element(self.override_row("h1-override", "Override the project-level HTTP/1 setting", |m| &mut m.h1_override, cx)),
                Part::Gap(10.),
                Part::Element(beside_row(self.tick("h1-reuse", "Reuse HTTP/1 connections if the server supports it", |m| &mut m.h1_reuse, |m| m.h1_override, cx), 16.)),
            ],
        );

        let mark = self.restore(
            10,
            |v, _, _| {
                let mut m = v.model.borrow_mut();
                m.h2_override = false;
                m.h2_default = true;
            },
            cx,
        );
        page.section_full(
            "HTTP version",
            None,
            Some(mark),
            None,
            vec![
                Part::text("Use this setting to control whether Intruder defaults to HTTP/1 or HTTP/2 for outbound connections over TLS during this attack."),
                Part::Element(self.override_row("h2-override", "Override the project-level HTTP/2 setting", |m| &mut m.h2_override, cx)),
                Part::Gap(10.),
                Part::Element(beside_row(self.tick("h2-default", "Default to HTTP/2 if the server supports it", |m| &mut m.h2_default, |m| m.h2_override, cx), 16.)),
            ],
        );
        page.set_min_width(500.);
        self.page = page;
    }

    fn override_row(&self, id: &'static str, label: &'static str, field: fn(&mut M) -> &mut bool, cx: &Context<Self>) -> Build {
        let (model, me) = (self.model.clone(), cx.entity().downgrade());
        build(move |_, _| {
            let p = palette();
            let on = *field(&mut model.borrow_mut());
            let flip = {
                let (model, me) = (model.clone(), me.clone());
                move |on: bool, _: &mut Window, cx: &mut App| {
                    *field(&mut model.borrow_mut()) = on;
                    let _ = me.update(cx, |_, cx| cx.notify());
                }
            };
            let flip = Rc::new(flip);
            let press = flip.clone();
            div()
                .relative()
                .w_full()
                .h(px(ui::tall(42.)))
                .bg(p.content)
                .border_1()
                .border_color(p.border)
                .child(div().absolute().left(px(12.)).top_0().bottom_0().flex().items_center().child(small_switch(id, on).on_toggle(move |on, window, cx| flip(on, window, cx))))
                .child(
                    div()
                        .id(ElementId::Name(format!("{id}-text").into()))
                        .absolute()
                        .left(px(46. + 2. * ui::font_growth() as f32))
                        .right_0()
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .plain_font()
                        .text_color(p.text)
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| press(!on, window, cx))
                        .child(ui::text(ui::sentence(label))),
                )
        })
    }
}

fn stack(radios: Vec<AnyElement>) -> Div {
    sections::column(5., radios.into_iter().map(|r| div().flex().items_center().h(px(ui::tall(20.))).child(r).into_any_element()))
}

fn beside(label: &'static str, choices: Vec<Build>) -> Build {
    build(move |window, cx| {
        let top = if ui::font_growth() == 0 { 3. } else { 2. };
        div().flex().w_full().gap(px(5.)).child(ui::label(label).flex_none().pt(px(top))).child(stack(choices.iter().map(|c| c(window, cx)).collect()))
    })
}

fn beside_row(check: Build, indent: f32) -> Build {
    build(move |window, cx| options_page::indent(div().flex().items_center().h(px(ui::tall(20.))).pl(px(2.)).child(check(window, cx)), indent))
}

impl Render for OptionsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.page.element(window, cx))
    }
}
