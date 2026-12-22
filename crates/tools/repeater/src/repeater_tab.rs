//! The widgets of one Repeater tab, its menus and its dialogs.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{HttpMessage, HttpMode, HttpService};
use rustsuite_core::repeater::{RepeaterSettingsPanel as Keys, RepeaterTab, TabSettingItem, TargetDialog};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs;
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::message_pair::MessagePair;
use rustsuite_ui::settings::settings_page::strut;
use rustsuite_ui::split_button::split_button;
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, FormRow, OptionDialog, Trigger, UiFont as _, act};

use crate::repeater_tool::{Repeater, RepeaterView, Then};

/// A 420px note, the form's padding and the dialog's own insets.
const TARGET_WIDTH: f32 = 420.0 + 2.0 * 10.0 + 2.0 * 16.0;

/// What gpui-component puts round a menu row's content: the menu's and the row's padding, the tick
/// column and its gap.
const MENU_ROW_CHROME: f32 = 2.0 * 4.0 + 2.0 * 8.0 + 12.0 + 4.0;

pub(crate) struct TabUi {
    pub(crate) id: u64,
    pub(crate) req: Entity<MessageEditor>,
    pub(crate) resp: Entity<MessageEditor>,
    pair: Entity<MessagePair>,
    /// The history's length and position when the response was last shown.
    pub(crate) shown: (usize, isize),
}

/// What a tab's editors are to show, copied out of the model.
pub(crate) struct Seen {
    id: u64,
    svc: HttpService,
    /// Filled only for a tab whose editors are still to be made.
    request: Vec<u8>,
    opened_empty: bool,
    notes: String,
    response: HttpMessage,
    /// The target and request the response answers.
    answered: (HttpService, HttpMessage),
    key: (usize, isize),
}

impl Seen {
    /// The response is shown again when this changes: the history's length and position.
    pub(crate) fn key(t: &RepeaterTab) -> (usize, isize) {
        (t.history().len(), t.history_pos())
    }

    pub(crate) fn of(t: &RepeaterTab, fresh: bool) -> Self {
        let answered = match usize::try_from(t.history_pos()).ok().and_then(|i| t.history().get(i)) {
            Some(s) => (s.svc.clone(), HttpMessage::new(s.request.clone())),
            None => (t.service(), HttpMessage::new(t.request.clone())),
        };
        Seen {
            id: t.id(),
            svc: t.service(),
            request: if fresh { t.request.clone() } else { Vec::new() },
            opened_empty: t.opened_empty(),
            notes: t.notes.clone(),
            response: t.response().clone(),
            answered,
            key: Self::key(t),
        }
    }
}

/// What the bars show of a tab, copied out of the model.
pub(crate) struct Bars {
    status: String,
    length: String,
    history: String,
    prev: bool,
    next: bool,
    can_send: bool,
    can_cancel: bool,
    target: String,
    known: bool,
    chip: &'static str,
}

impl Bars {
    pub(crate) fn of(t: &RepeaterTab) -> Self {
        Bars {
            status: t.status().to_string(),
            length: t.length_label().to_string(),
            history: t.history_label(),
            prev: t.prev_enabled(),
            next: t.next_enabled(),
            can_send: t.can_send(),
            can_cancel: t.can_cancel(),
            target: t.target_label(),
            known: t.target_known(),
            chip: t.version_chip(),
        }
    }
}

impl TabUi {
    pub(crate) fn new(core: &Arc<Repeater>, s: &Seen, window: &mut Window, cx: &mut Context<RepeaterView>) -> Self {
        let id = s.id;
        let ctx = core.ctx.clone();
        let req = cx.new(|cx| MessageEditor::new(Some(ctx.clone()), MessageEditorModel::REQUEST, true, window, cx));
        let resp = cx.new(|cx| MessageEditor::new(Some(ctx), MessageEditorModel::RESPONSE, false, window, cx));
        for editor in [&req, &resp] {
            let core = core.clone();
            editor.update(cx, |e, _| {
                e.set_tool_docs(Some("Repeater"));
                e.set_history_saver(move |window, cx| save_entire_history(&core, id, window, cx));
            });
        }
        let (target, typed, view, me) = (core.clone(), core.clone(), cx.entity().downgrade(), req.downgrade());
        req.update(cx, |e, cx| {
            e.set_target_setter(move |svc, _, cx| {
                if let Some(svc) = svc {
                    target.with_tab(id, |t| t.use_target(&svc));
                }
                let _ = view.update(cx, |_, cx| cx.notify());
            });
            e.set_message(Some(s.svc.clone()), Some(HttpMessage::new(s.request.clone())), None, cx);
            e.set_change_listener(move |_, cx| {
                if let Some(editor) = me.upgrade() {
                    let bytes = editor.read(cx).bytes().to_vec();
                    typed.with_tab(id, |t| t.request = bytes);
                }
            });
            if s.opened_empty {
                e.select_view("Raw", cx);
            }
        });
        let pair = cx.new(|cx| {
            let mut pair = MessagePair::new(req.clone(), resp.clone(), cx);
            pair.set_blank(false, cx);
            pair
        });
        resp.update(cx, |e, cx| e.set_hide_when_empty(true, cx));
        let tab = TabUi { id, req, resp, pair, shown: s.key };
        tab.show_notes(core, &s.notes, window, cx);
        if !s.response.raw().is_empty() {
            tab.resp.update(cx, |e, cx| e.set_message(Some(s.answered.0.clone()), Some(s.response.clone()), Some(s.answered.1.clone()), cx));
        }
        tab
    }

    pub(crate) fn show_notes(&self, core: &Arc<Repeater>, notes: &str, window: &mut Window, cx: &mut Context<RepeaterView>) {
        let (id, core) = (self.id, core.clone());
        let keep = move |text: &str, _: &mut App| {
            core.with_tab(id, |t| t.notes = text.to_string());
        };
        self.resp.update(cx, |e, cx| e.keep_notes(notes, keep, window, cx));
    }

    pub(crate) fn show_response(&mut self, s: &Seen, cx: &mut Context<RepeaterView>) {
        self.shown = s.key;
        self.resp.update(cx, |e, cx| e.set_message(Some(s.answered.0.clone()), Some(s.response.clone()), Some(s.answered.1.clone()), cx));
    }

    pub(crate) fn render(&self, b: Bars, core: &Arc<Repeater>, cx: &Context<RepeaterView>) -> Div {
        let p = palette();
        let id = self.id;
        let view = cx.entity().downgrade();
        let h = ui::tall(23.);
        let send = ui::primary_button("repeater-send-button", "Send", Some("Send the request"))
            .w(px(ui::column(61., "Send", true, cx)))
            .h(px(h))
            .p(px(0.))
            .disabled(!b.can_send)
            .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| v.send(id, window, cx)));
        let (c, v) = (core.clone(), view.clone());
        let gear = FlatButton::new("repeater-gear-button", "")
            .icon(glyphs::gear(17., p.text))
            .w(px(h))
            .h(px(h))
            .p(px(0.))
            .gap(px(0.))
            .tip(RepeaterTab::SETTINGS_HEAD)
            .dropdown_menu(move |m, window, cx| settings_menu(m, &c, &v, id, true, window, cx));
        let cancel = ui::button("repeater-cancel-button", "Cancel")
            .w(px(ui::column(79., "Cancel", true, cx)))
            .h(px(h))
            .p(px(0.))
            .disabled(!b.can_cancel)
            .on_click(cx.listener(move |v, _: &ClickEvent, window, cx| v.cancel(id, window, cx)));
        let step = |forward: bool, enabled: bool, tip: &str| {
            let (c, v, dir) = (core.clone(), view.clone(), if forward { 1 } else { -1 });
            split_button(if forward { "repeater-next-button" } else { "repeater-prev-button" }, forward, tip)
                .disabled(!enabled)
                .on_action(act(cx, move |view: &mut RepeaterView, window, cx| view.navigate(id, dir, window, cx)))
                .on_menu(move |m, _, _| history_menu(m, &c, &v, id, dir))
        };
        let left = div()
            .flex()
            .flex_none()
            .items_center()
            .child(div().id("repeater-send").child(send).test_support())
            .child(strut(5.))
            .child(div().id("repeater-gear").child(gear).test_support())
            .child(strut(5.))
            .child(div().id("repeater-cancel").child(cancel).test_support())
            .child(strut(5.))
            .child(div().id("repeater-prev").child(step(false, b.prev, "Previous request and response in this tab")).test_support())
            .child(strut(5.))
            .child(div().id("repeater-next").child(step(true, b.next, "Next request and response in this tab")).test_support())
            .child(strut(10.))
            .child(div().flex_none().w(px(60.)).h(px(h)).flex().items_center().plain_font().text_color(p.text).child(ui::text(b.history)));

        let pencil = glyphs::button(
            "repeater-target-button",
            glyphs::trimmed(glyphs::pencil(25., p.text)),
            TargetDialog::TITLE,
            act(cx, move |v: &mut RepeaterView, window, cx| v.target_dialog(id, None, window, cx)),
        )
        .p(px(0.));
        let (c, v) = (core.clone(), view);
        let chip = Trigger::new("repeater-version-chip")
            .plain_font()
            .text_color(p.text)
            .map(|d| ui::tooltip(d, "HTTP version used by this tab; click to change"))
            .child(ui::text(b.chip))
            .dropdown_menu(move |m, _, _| version_items(m, &c, &v, id));
        let help = div()
            .id("repeater-help")
            .flex_none()
            .cursor_pointer()
            .map(|d| ui::tooltip(d, ui::tip("About Repeater")))
            .on_click(|_, window, cx| ui::message_dialog(window, cx, DialogKind::Info, RepeaterTab::HELP_TITLE, RepeaterTab::HELP))
            .child(glyphs::help(21. + (ui::font_growth() / 2) as f32, p.text));
        // Without a target the row keeps its height.
        let right = div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(h))
            .child(ui::bold(&b.target))
            .child(strut(10.))
            .child(div().id("repeater-target").child(pencil).test_support())
            .when(b.known, |d| {
                d.child(strut(11.)).child(div().flex_none().w(px(1.)).h(px(h)).bg(p.border)).child(strut(10.)).child(div().id("repeater-version").child(chip).test_support())
            })
            .child(strut(10.))
            .when(!b.known, |d| d.child(strut(1.)))
            .child(help);
        let north = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .overflow_hidden()
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .pt(px(10.))
            .pl(px(10.))
            .pb(px(9.))
            .pr(px(10.))
            .child(left)
            .child(right);
        let south = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(27.))
            .bg(p.bg)
            .border_t_1()
            .border_color(p.border)
            .pl(px(5.))
            .pr(px(5.))
            .plain_font()
            .text_color(p.text)
            .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(ui::text(b.status)))
            .child(div().flex_none().whitespace_nowrap().child(ui::text(b.length)));
        div().size_full().flex().flex_col().child(north).child(div().flex_1().min_h_0().child(self.pair.clone())).child(south)
    }
}

/// With `full`, the menu the gear opens, with its heading and "HTTP version"; without, the rows
/// between, as the tool menu takes them.
pub(crate) fn settings_menu(
    mut m: PopupMenu,
    core: &Arc<Repeater>,
    view: &WeakEntity<RepeaterView>,
    id: u64,
    full: bool,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some((on, follow, timeout, custom, mode)) = core.with_tab(id, |t| {
        let on = RepeaterTab::SETTINGS_ITEMS.map(|item| matches!(item, TabSettingItem::Toggle(_, key) if t.on(key)));
        (on, t.setting(Keys::FOLLOW), t.setting(Keys::STREAM_TIMEOUT), t.custom_timeout_item(), t.mode())
    }) else {
        return m;
    };
    if full {
        let (c, menu) = (core.clone(), cx.entity().downgrade());
        let head = PopupMenuItem::element(move |_, _| {
            let (c, menu) = (c.clone(), menu.clone());
            div()
                .flex()
                .flex_grow(1.)
                .items_center()
                .justify_between()
                .gap(px(10.))
                .pt(px(4.))
                .pb(px(4.))
                .pl(px(10.))
                .pr(px(10.))
                .child(ui::bold(RepeaterTab::SETTINGS_HEAD))
                .child(ui::button("repeater-restore-defaults", RepeaterTab::RESTORE_DEFAULTS).on_click(move |_, _, cx| {
                    c.with_tab(id, RepeaterTab::restore_global_defaults);
                    let _ = menu.update(cx, |_, cx| cx.emit(DismissEvent));
                }))
        });
        let size = ui::font_size();
        let button = 2.0 * 20.0 + 2.0 + ui::text_width(&ui::sentence(RepeaterTab::RESTORE_DEFAULTS), size, true, cx);
        let width = 30.0 + ui::text_width(RepeaterTab::SETTINGS_HEAD, size, true, cx) + button + MENU_ROW_CHROME;
        m = m.min_w(px(width)).item(head.disabled(true)).separator();
    }
    for (k, item) in RepeaterTab::SETTINGS_ITEMS.into_iter().enumerate() {
        m = match item {
            TabSettingItem::Toggle(label, key) => {
                let (c, now) = (core.clone(), on[k]);
                m.item(PopupMenuItem::new(label).checked(now).on_click(move |_, _, _| {
                    c.with_tab(id, |t| t.set_override(key, if now { "false" } else { "true" }));
                }))
            }
            TabSettingItem::Follow => {
                let (c, follow) = (core.clone(), follow.clone());
                m.submenu(item.label(), window, cx, move |mut s, _, _| {
                    for (value, label) in Keys::FOLLOW_VALUES.into_iter().zip(Keys::FOLLOW_LABELS) {
                        let c = c.clone();
                        s = s.item(PopupMenuItem::new(label).checked(follow == value).on_click(move |_, _, _| {
                            c.with_tab(id, |t| t.set_override(Keys::FOLLOW, value));
                        }));
                    }
                    s
                })
            }
            TabSettingItem::StreamTimeout => {
                let (c, v, timeout, custom) = (core.clone(), view.clone(), timeout.clone(), custom.clone());
                m.submenu(item.label(), window, cx, move |mut s, _, _| {
                    for (label, seconds) in RepeaterTab::TIMEOUT_CHOICES {
                        let c = c.clone();
                        s = s.item(PopupMenuItem::new(label).checked(timeout == seconds).on_click(move |_, _, _| {
                            c.with_tab(id, |t| t.set_override(Keys::STREAM_TIMEOUT, seconds));
                        }));
                    }
                    let (v, current) = (v.clone(), timeout.clone());
                    s.item(PopupMenuItem::new(custom.0.clone()).checked(custom.1).on_click(move |_, window, cx| {
                        let v = v.clone();
                        ui::input_dialog_with(window, cx, "Input", RepeaterTab::TIMEOUT_PROMPT, &current, move |typed, _, cx| {
                            let _ = v.update(cx, |view, cx| {
                                view.core.with_tab(id, |t| t.set_custom_timeout(Some(&typed)));
                                cx.notify();
                            });
                        });
                    }))
                })
            }
            TabSettingItem::HttpVersion if full => {
                let (c, v) = (core.clone(), view.clone());
                m.submenu(item.label(), window, cx, move |s, _, _| mode_items(s, &c, &v, id, mode))
            }
            TabSettingItem::HttpVersion => m,
        };
    }
    m
}

fn mode_items(mut m: PopupMenu, core: &Arc<Repeater>, view: &WeakEntity<RepeaterView>, id: u64, now: HttpMode) -> PopupMenu {
    for &mode in HttpMode::values() {
        let (c, v) = (core.clone(), view.clone());
        m = m.item(PopupMenuItem::new(mode.to_string()).checked(mode == now).on_click(move |_, _, cx| {
            c.with_tab(id, |t| t.set_mode(mode));
            let _ = v.update(cx, |_, cx| cx.notify());
        }));
    }
    m
}

fn version_items(m: PopupMenu, core: &Arc<Repeater>, view: &WeakEntity<RepeaterView>, id: u64) -> PopupMenu {
    match core.with_tab(id, |t| t.mode()) {
        Some(now) => mode_items(m, core, view, id, now),
        None => m,
    }
}

fn history_menu(mut m: PopupMenu, core: &Arc<Repeater>, view: &WeakEntity<RepeaterView>, id: u64, dir: isize) -> PopupMenu {
    for (delta, label) in core.with_tab(id, |t| t.history_menu(dir)).unwrap_or_default() {
        m = m.item(match delta {
            Some(delta) => {
                let v = view.clone();
                PopupMenuItem::new(label).on_click(move |_, window, cx| {
                    let _ = v.update(cx, |v, cx| v.navigate(id, delta, window, cx));
                })
            }
            None => PopupMenuItem::new(label).disabled(true),
        });
    }
    m
}

fn save_entire_history(core: &Arc<Repeater>, id: u64, window: &mut Window, cx: &mut App) {
    let Some(history) = core.with_tab(id, |t| t.history().to_vec()) else { return };
    if history.is_empty() {
        ui::message_dialog(window, cx, DialogKind::Info, RepeaterTab::SAVE_HISTORY, RepeaterTab::NOTHING_SENT);
        return;
    }
    let mut chooser = FileChooser::new();
    chooser.set_dialog_title(RepeaterTab::SAVE_HISTORY);
    chooser.show_save_dialog(window, cx, move |path, window, cx| {
        let Some(path) = path else { return };
        let handle = window.window_handle();
        cx.spawn(async move |cx| {
            let written = cx.background_executor().spawn(async move { RepeaterTab::save_history(&history, &path) }).await;
            if let Err(text) = written {
                let _ = handle.update(cx, move |_, window, cx| ui::message_dialog(window, cx, DialogKind::Error, RepeaterTab::SAVE_HISTORY, text));
            }
        })
        .detach();
    });
}

impl RepeaterView {
    /// Opens on the tab's target, or with none yet on the request's Host header. `then` runs once the
    /// dialog has closed, either way.
    pub(crate) fn target_dialog(&mut self, id: u64, then: Option<Then>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.core.with_tab(id, |t| t.target_dialog()) else { return };
        let host = cx.new(|cx| ui::field_state(&d.host, window, cx));
        let port = cx.new(|cx| ui::field_state(&d.port, window, cx));
        let (sni, https) = (Rc::new(Cell::new(d.override_sni)), Rc::new(Cell::new(d.https)));
        let body = {
            let (host, port, sni, https) = (host.clone(), port.clone(), sni.clone(), https.clone());
            move |_: &mut Window, cx: &mut App| target_form(&host, &port, &sni, &https, cx)
        };
        let (then, view, field) = (Cell::new(then), cx.entity().downgrade(), host.clone());
        OptionDialog::new(TargetDialog::TITLE).buttons(&["OK", "Cancel"]).width(TARGET_WIDTH).show(window, cx, body, move |answer, window, cx| {
            let given = (answer == Some(0)).then(|| TargetDialog {
                host: host.read(cx).value().to_string(),
                override_sni: sni.get(),
                port: port.read(cx).value().to_string(),
                https: https.get(),
            });
            let then = then.take();
            let _ = view.update(cx, |v, cx| {
                if let Some(d) = &given {
                    v.core.with_tab(id, |t| t.apply_target(d));
                }
                if let Some(f) = then {
                    f(v, window, cx);
                }
                cx.notify();
            });
        });
        // Once the dialog has taken the focus, hand it to the host field.
        window.defer(cx, move |window, cx| {
            field.update(cx, |s, cx| {
                s.focus(window, cx);
                s.select_all(window, cx);
            })
        });
    }
}

/// A port that is the old scheme's default follows "Use HTTPS".
fn target_form(host: &Entity<InputState>, port: &Entity<InputState>, sni: &Rc<Cell<bool>>, https: &Rc<Cell<bool>>, cx: &mut App) -> AnyElement {
    let (sni_on, https_on) = (sni.clone(), https.clone());
    let follow = port.clone();
    div()
        .flex()
        .flex_col()
        .items_start()
        .p(px(10.))
        .child(ui::note(TargetDialog::NOTE, cx).w(px(420.)))
        .child(ui::form(vec![FormRow::new("Host:", ui::field(host).id("repeater-target-host"))], cx))
        .child(ui::check("repeater-target-sni", "Override SNI", sni.get()).on_change(move |on, window, _| {
            sni_on.set(on);
            window.refresh();
        }))
        .child(ui::form(vec![FormRow::natural("Port:", ui::short_field(port, cx).id("repeater-target-port"))], cx))
        .child(ui::check("repeater-target-https", "Use HTTPS", https.get()).on_change(move |on, window, cx| {
            https_on.set(on);
            let before = follow.read(cx).value().to_string();
            let mut d = TargetDialog { host: String::new(), override_sni: false, port: before.clone(), https: !on };
            d.set_https(on);
            if d.port != before {
                follow.update(cx, |s, cx| s.set_value(d.port, window, cx));
            }
            window.refresh();
        }))
        .into_any_element()
}
