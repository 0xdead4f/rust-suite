//! Settings > Network: Connections, DNS, TLS and HTTP.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{Bytes, NetworkConfig, Settings, SettingsWatch, SuiteContext, split_rows};
use rustsuite_core::ui::{FileFilter, absolute, io_message};
use rustsuite_proxy::upstream_proxy_panel::UpstreamProxyPanel;
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::options_page::{self, Part, build, field_row};
use rustsuite_ui::scope_editor::ScopeEditor;
use rustsuite_ui::sections;
use rustsuite_ui::settings::keyed_table::{KeyedTable, RowSink};
use rustsuite_ui::settings::settings_page::{self as sp, Kind, SettingsPage, clear_prefix};
use rustsuite_ui::small_switch::small_switch;
use rustsuite_ui::theme::check_icon::check_icon;
use rustsuite_ui::theme::{flat_table, palette};
use rustsuite_ui::ui::{self, DialogKind, FormRow, Growth, OptionDialog, UiFont as _};

/// The insets of an in-window dialog, 16 each side.
const DIALOG_INSETS: f32 = 32.0;

fn checks(s: &Arc<Settings>, list: &[(&str, bool, &str)], cx: &App) -> Vec<Part> {
    list.iter().map(|&(key, def, text)| Part::toggle(sp::check(s, key, def, text, cx))).collect()
}

fn set_defaults(s: &Arc<Settings>, list: &[(&'static str, bool, &'static str)]) -> ui::Callback {
    let (s, list) = (s.clone(), list.to_vec());
    Rc::new(move |_, _| {
        for (key, def, _) in &list {
            s.set_bool(key, *def);
        }
    })
}

fn socks_status(s: &Settings) -> SharedString {
    let host = s.get("socks.host", "");
    if host.is_empty() { "No proxy configured.".into() } else { format!("SOCKS proxy: {host}:{}", s.get_int("socks.port", 1080)).into() }
}

pub fn connections(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-connections");
        let auth = KeyedTable::new(
            "auth-platform",
            &s,
            "auth.platform.rows",
            &["Enabled", "Destination host", "Type", "Username", "Password", "Domain", "Domain hostname"],
            150.0,
            &[],
            window,
            cx,
        )
        .hide("Password", cx)
        .choices("Type", &["Basic", "NTLMv2", "Digest"])
        .size(510.0, 150.0)
        .buttons(87.0, 32.0, 10.0)
        .widths(&[60.0, 149.0, 72.0, 60.0, 60.0, 109.0], cx)
        .into_entity(window, cx);
        let rs = s.clone();
        p.block(
            "Platform authentication",
            Kind::Both,
            Some(
                "You can configure RustSuite to carry out platform authentication to destination web servers automatically (Basic, NTLM, Digest). \
                 Use these settings to manage your platform authentication credentials, per destination host.",
            ),
            Some(Rc::new(move |_, _| {
                rs.set_bool("auth.platform", true);
                rs.set("auth.platform.rows", "");
                rs.set_bool("auth.prompt", false);
            })),
            vec![
                sp::override_row(&s, "auth.overrideProject", cx),
                Part::toggle(sp::check(&s, "auth.platform", true, "Do platform authentication", cx)),
                Part::Gap(5.0),
                Part::element(auth),
                Part::Gap(5.0),
                Part::toggle(sp::check(&s, "auth.prompt", false, "Prompt for credentials on platform authentication failure", cx)),
            ],
        );

        const TIMEOUTS: [(&str, &str, i32); 5] = [
            ("Connect:", "timeout.connect", 120),
            ("Normal:", "timeout.read", 120),
            ("Open-ended responses:", "timeout.openEnded", 10),
            ("Domain name resolution:", "timeout.dns", 300),
            ("Failed domain name resolution:", "timeout.dnsFailed", 60),
        ];
        let rows = TIMEOUTS
            .iter()
            .map(|&(label, key, def)| {
                let f = sp::number(&s, key, def, 6, window, cx);
                field_row(label, build(move |_, cx| f.element(cx)), Some(""))
            })
            .collect();
        let rs = s.clone();
        p.block(
            "Timeouts",
            Kind::Project,
            Some(
                "Use these settings to specify the timeouts to be used for various network tasks. Values are in seconds. If an option is set to zero, \
                 then that function will never time out. Left blank, it takes its default.",
            ),
            Some(Rc::new(move |_, _| {
                for (_, key, def) in TIMEOUTS {
                    rs.set_int(key, def);
                }
            })),
            rows,
        );

        let upstream = cx.new(|cx| UpstreamProxyPanel::new(ctx, window, cx));
        p.block(
            "Upstream proxy servers",
            Kind::Both,
            Some(
                "Use these settings to control whether RustSuite sends outgoing requests to an upstream proxy server, or directly to the destination \
                 web server. The first rule that matches each destination host is used. To send all traffic to a single proxy server, create a rule \
                 with * as the destination host.",
            ),
            None,
            vec![sp::override_row(&s, "upstream.overrideProject", cx), Part::element(upstream)],
        );

        let enabled = sp::check(&s, "socks.enabled", false, "", cx);
        let indent = 22.0 + 3.0 * ui::font_growth() as f32;
        let use_socks = Part::with(move |_, _| {
            let (a, b) = (enabled.clone(), enabled.clone());
            sp::line(
                20.0,
                vec![
                    sp::strut(2.0),
                    small_switch("socks-enabled", enabled.is_selected())
                        .on_toggle(move |on, window, _| {
                            a.set_selected(on);
                            window.refresh();
                        })
                        .into_any_element(),
                    sp::strut(6.0),
                    sections::caption("Use SOCKS proxy")
                        .id("socks-enabled-label")
                        .on_mouse_down(MouseButton::Left, move |_, window, _| {
                            b.set_selected(!b.is_selected());
                            window.refresh();
                        })
                        .into_any_element(),
                ],
            )
        });
        let (shown, cs) = (s.clone(), s.clone());
        let configure = Part::with(move |_, cx| {
            let s = cs.clone();
            let button =
                ui::button_tip("socks-configure", "Configure", "set the SOCKS proxy host, port and credentials").on_click(move |_, window, cx| configure_socks(&s, window, cx));
            options_page::indent(ui::sized(button, 98.0, Growth::Text { text: "Configure", bold: true }, cx), indent)
        });
        let bypass = cx.new(|cx| HostList::new(&s, "socks.bypass", &[], "Enter a new item", 150.0, window, cx));
        let rs = s.clone();
        p.block(
            "SOCKS proxy",
            Kind::Both,
            Some(
                "Use these settings to configure RustSuite to use a SOCKS proxy for all outgoing communications. This setting is applied at the TCP \
                 level, and all outbound requests will be sent via this proxy. If you have configured rules for upstream HTTP proxy servers, then \
                 requests to upstream proxies will be sent via the SOCKS proxy configured here.",
            ),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "socks."))),
            vec![
                sp::override_row(&s, "socks.overrideProject", cx),
                use_socks,
                Part::Gap(0.0),
                Part::with(move |_, _| options_page::indent(ui::label(&socks_status(&shown)).id("socks-status"), indent)),
                Part::Gap(2.0),
                configure,
                Part::Gap(3.0),
                Part::with(move |_, _| options_page::indent(sections::caption("If you want certain hosts to bypass the SOCKS proxy, specify them here."), indent)),
                Part::with(move |_, _| sections::fill(div().pl(px(indent)).child(bypass.clone()))),
            ],
        );
        p
    })
}

type SocksForm = (Entity<InputState>, Entity<InputState>, Entity<InputState>, Entity<InputState>, Rc<Cell<bool>>);

fn configure_socks(s: &Arc<Settings>, window: &mut Window, cx: &mut App) {
    let host = cx.new(|cx| ui::field_state(&s.get("socks.host", ""), window, cx));
    let port = cx.new(|cx| ui::field_state(&s.get("socks.port", "1080"), window, cx));
    let user = cx.new(|cx| ui::field_state(&s.get("socks.user", ""), window, cx));
    let pass = cx.new(|cx| ui::password_state(&s.get("socks.password", ""), window, cx));
    let dns = Rc::new(Cell::new(s.get_bool("socks.dns", true)));
    socks_form(s.clone(), Rc::new((host, port, user, pass, dns)), window, cx);
}

/// A port that is not one is said so and the form shown again as typed; left blank it is 1080.
fn socks_form(s: Arc<Settings>, form: Rc<SocksForm>, window: &mut Window, cx: &mut App) {
    let label_w = ["Host:", "Port:", "Username:", "Password:"].iter().map(|l| ui::text_width(l, ui::font_size(), false, cx).ceil()).fold(0.0, f32::max);
    let width = label_w + 5.0 + ui::columns_width(ui::FIELD_COLUMNS, cx) + 20.0 + DIALOG_INSETS;
    let body = form.clone();
    OptionDialog::new("SOCKS proxy").width(width).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, cx| {
            let (host, port, user, pass, dns) = &*body;
            let flag = dns.clone();
            div()
                .p(px(10.))
                .child(ui::form(
                    vec![
                        FormRow::new("Host:", ui::field(host).id("socks-host")),
                        FormRow::natural("Port:", ui::short_field(port, cx).id("socks-port")),
                        FormRow::new("Username:", ui::field(user).id("socks-user")),
                        FormRow::new("Password:", ui::field(pass).id("socks-password")),
                    ],
                    cx,
                ))
                .child(ui::check("socks-dns", "Do DNS lookups over SOCKS proxy", dns.get()).on_change(move |on, window, _| {
                    flag.set(on);
                    window.refresh();
                }))
                .into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let (host, port, user, pass, dns) = &*form;
            let text = |e: &Entity<InputState>| e.read(cx).value().to_string();
            let typed = text(port);
            let number = match Bytes::trim(&typed) {
                "" => Some(1080),
                n => n.parse::<i32>().ok().filter(|n| (1..=65535).contains(n)),
            };
            let Some(number) = number else {
                let (s, form) = (s.clone(), form.clone());
                OptionDialog::new("SOCKS proxy").kind(DialogKind::Error).show(
                    window,
                    cx,
                    |_, _| ui::text("The port must be a number from 1 to 65535.").into_any_element(),
                    move |_, window, cx| socks_form(s.clone(), form.clone(), window, cx),
                );
                return;
            };
            s.set("socks.host", text(host).trim());
            s.set_int("socks.port", number);
            s.set("socks.user", text(user).trim());
            s.set("socks.password", &text(pass));
            s.set_bool("socks.dns", dns.get());
            cx.refresh_windows();
        },
    );
}

fn line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// A list kept one item to a line under `key`.
pub struct HostList {
    settings: Arc<Settings>,
    key: String,
    defaults: String,
    _follow: SettingsWatch,
    model: Vec<String>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    entry: Entity<InputState>,
    height: f32,
}

impl HostList {
    /// With nothing stored the list holds `defaults`, so clearing it brings them back the next time
    /// the page is built.
    pub fn new(settings: &Arc<Settings>, key: &str, defaults: &[&str], placeholder: &str, height: f32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let entry = cx.new(|cx| ui::field_state("", window, cx).placeholder(placeholder.to_string()));
        cx.subscribe_in(&entry, window, |this: &mut Self, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.add_entry(window, cx);
            }
        })
        .detach();
        let this = cx.weak_entity();
        let _follow = sp::follow(settings, key, cx, move |cx| {
            let _ = this.update(cx, |v, cx| v.reload(cx));
        });
        let (settings, key, defaults) = (settings.clone(), key.to_string(), defaults.join("\n"));
        let mut v = HostList { settings, key, defaults, _follow, model: Vec::new(), selected: BTreeSet::new(), anchor: None, entry, height };
        v.read(v.settings.get(&v.key, ""));
        v
    }

    fn read(&mut self, stored: String) {
        let text = if stored.is_empty() { &self.defaults } else { &stored };
        self.model = text.split('\n').map(|line| line.split('\t').next().unwrap_or("").trim().to_string()).filter(|h| !h.is_empty()).collect();
        self.selected.clear();
        self.anchor = None;
    }

    /// Read the list again if something else changed the key.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let stored = self.settings.get(&self.key, "");
        if stored != self.serialize() {
            self.read(stored);
            cx.notify();
        }
    }

    fn serialize(&self) -> String {
        self.model.iter().map(|h| format!("{h}\n")).collect()
    }

    fn store(&self) {
        self.settings.set(&self.key, &self.serialize());
    }

    pub fn add_all(&mut self, text: &str, cx: &mut Context<Self>) {
        for line in text.split(line_break) {
            let h = line.trim();
            if !h.is_empty() && !self.model.iter().any(|m| m == h) {
                self.model.push(h.to_string());
            }
        }
        self.store();
        cx.notify();
    }

    fn add_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.entry.read(cx).value().to_string();
        self.add_all(&text, cx);
        self.entry.update(cx, |e, cx| e.set_value("", window, cx));
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
            self.add_all(&text, cx);
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            let Some(path) = path else { return };
            let _ = me.update(cx, |_, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let p = path.clone();
                    let read = cx.background_executor().spawn(async move { std::fs::read_to_string(&p) }).await;
                    let _ = this.update_in(cx, |v: &mut Self, window, cx| match read {
                        Ok(text) => v.add_all(&text, cx),
                        Err(e) => ui::message_dialog(window, cx, DialogKind::Error, "Load", format!("The file could not be read: {}", io_message(&e, &path))),
                    });
                })
                .detach();
            });
        });
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        for &i in self.selected.iter().rev() {
            if i < self.model.len() {
                self.model.remove(i);
            }
        }
        self.selected.clear();
        self.anchor = None;
        self.store();
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        self.model.clear();
        self.selected.clear();
        self.anchor = None;
        self.store();
        cx.notify();
    }

    /// Command (Control) toggles the row; Shift selects from the last one pressed.
    fn press(&mut self, row: usize, m: Modifiers, cx: &mut Context<Self>) {
        if m.shift
            && let Some(a) = self.anchor
        {
            self.selected = (a.min(row)..=a.max(row)).collect();
        } else if m.platform || m.control {
            if !self.selected.remove(&row) {
                self.selected.insert(row);
            }
            self.anchor = Some(row);
        } else {
            self.selected = BTreeSet::from([row]);
            self.anchor = Some(row);
        }
        cx.notify();
    }
}

impl Render for HostList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let (w, h) = (ui::button_block(1).0, ui::tall(22.));
        let b = |id: &'static str, text: &str| ui::button(id, text).w(px(w)).h(px(h));
        let column = ui::button_column(vec![
            b("host-list-paste", "Paste").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.paste(cx))),
            b("host-list-load", "Load...").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.load(window, cx))),
            b("host-list-remove", "Remove").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.remove(cx))),
            b("host-list-clear", "Clear").on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.clear(cx))),
        ]);
        let row_h = ui::font_height() + 2.0;
        let rows = self.model.iter().enumerate().map(|(i, host)| {
            div()
                .id(("host-list-row", i))
                .flex()
                .flex_none()
                .items_center()
                .h(px(row_h))
                .pl(px(6.))
                .when(self.selected.contains(&i), |d| d.bg(p.accent_light))
                .whitespace_nowrap()
                .child(ui::text(host.clone()))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| this.press(i, e.modifiers, cx)))
        });
        let list = ui::table_box(div().id("host-list").size_full().overflow_y_scroll().plain_font().text_color(p.text).children(rows));
        div().flex().flex_col().w_full().gap(px(5.)).child(div().flex().w_full().gap(px(5.)).child(column).child(div().flex_1().min_w_0().h(px(self.height)).child(list))).child(
            div()
                .flex()
                .items_center()
                .w_full()
                .gap(px(5.))
                .child(b("host-list-add", "Add").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add_entry(window, cx))))
                .child(div().flex_1().min_w_0().child(ui::field(&self.entry).id("host-list-entry"))),
        )
    }
}

pub fn dns(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-dns");
        let r = sp::radios(&s, "dns.mode", "system", &["system", "ipv4", "ipv6"], &["Use system's default behavior", "Prefer IPv4", "Prefer IPv6"]);
        let rs = s.clone();
        p.block(
            "Preferred IP version for DNS resolution",
            Kind::Project,
            Some("Use this setting to choose how RustSuite prioritizes IP addresses during DNS lookups."),
            Some(Rc::new(move |_, _| rs.set("dns.mode", "system"))),
            r.parts(),
        );
        let overrides = KeyedTable::new("dns-overrides", &s, "dns.overrides", &["Enabled", "Hostname", "IP address"], 150.0, &[], window, cx)
            .size(360.0, 150.0)
            .widths(&[60.0, 149.0, 150.0], cx)
            .check(|row| NetworkConfig::literal_ip(&row[2]).is_none().then_some("Enter an IP address, for example 192.0.2.10."))
            .into_entity(window, cx);
        let (rs, now) = (s.clone(), s.clone());
        // A row stored without the form's check fails its requests: shown here in the same words.
        let shown: RefCell<(String, Vec<SharedString>)> = RefCell::default();
        let table = Part::with(move |_, _| {
            let rows = now.get(NetworkConfig::DNS_OVERRIDES, "");
            let mut shown = shown.borrow_mut();
            if shown.0 != rows {
                let failing = failing_overrides(&rows);
                *shown = (rows, failing);
            }
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.))
                .child(overrides.clone())
                .children(shown.1.iter().map(|t| div().text_color(ui::error_red()).child(ui::text(t.clone()))))
        });
        p.block(
            "Hostname resolution overrides",
            Kind::Project,
            Some("Use these settings to specify mappings of hostnames to IP addresses."),
            Some(Rc::new(move |_, _| rs.remove("dns.overrides"))),
            vec![table],
        );
        p
    })
}

/// Why requests to each host fail, once a host: its first row in force decides.
fn failing_overrides(rows: &str) -> Vec<SharedString> {
    let mut decided = HashSet::new();
    split_rows(rows, "\n")
        .into_iter()
        .filter_map(|line| {
            let host = Bytes::trim(line.split('\t').nth(1)?);
            // Given its own row alone, override_ip reads it, and words the error, as requests do.
            let ip = NetworkConfig::override_ip(line, host)?;
            if !decided.insert(host.to_ascii_lowercase()) {
                return None;
            }
            ip.err().map(|e| e.to_string().into())
        })
        .collect()
}

pub struct TlsList {
    settings: Arc<Settings>,
    key: &'static str,
    names: Vec<String>,
    on: Vec<bool>,
    columns: Vec<Column>,
    selected: Option<usize>,
}

impl TlsList {
    fn new(settings: &Arc<Settings>, key: &'static str, names: Vec<String>, head: &str, width: f32) -> Self {
        // Nothing chosen yet means everything: the list starts from what "all" would use.
        let saved = settings.get(key, "");
        let chosen: HashSet<String> = if saved.trim().is_empty() { names.iter().cloned().collect() } else { saved.split(',').map(|n| n.trim().to_string()).collect() };
        let on = names.iter().map(|n| chosen.contains(n)).collect();
        let columns = flat_table::exact_widths(vec![flat_table::column("enabled", "Enabled", true), flat_table::column("name", head, false)], &[60.0, width - 62.0]);
        TlsList { settings: settings.clone(), key, names, on, columns, selected: None }
    }

    fn toggle(&mut self, row: usize) {
        self.on[row] = !self.on[row];
        let joined: Vec<&str> = self.names.iter().zip(&self.on).filter(|(_, on)| **on).map(|(n, _)| n.as_str()).collect();
        self.settings.set(self.key, &joined.join(","));
    }
}

impl flat_table::Selects for TlsList {
    fn set_selected(&mut self, row: Option<usize>) {
        self.selected = row;
    }
}

impl TableDelegate for TlsList {
    fn columns_count(&self, _: &App) -> usize {
        2
    }

    fn rows_count(&self, _: &App) -> usize {
        self.names.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        self.columns[col_ix].clone()
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        flat_table::th(("th", col_ix), self.columns[col_ix].name.clone(), None)
    }

    fn render_tr(&mut self, row_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        flat_table::tr(("tls-row", row_ix), row_ix, (self.selected == Some(row_ix)).then(ui::selection), cx)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        if col_ix == 0 {
            return div()
                .id((self.key, row_ix))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |t, _: &ClickEvent, _, cx| {
                    t.delegate_mut().toggle(row_ix);
                    cx.notify();
                }))
                .child(check_icon(false, self.on[row_ix], true, false))
                .into_any_element();
        }
        div().plain_font().whitespace_nowrap().overflow_hidden().text_color(palette().text).child(ui::text(self.names[row_ix].clone())).into_any_element()
    }
}

fn custom_tls(s: &Arc<Settings>, window: &mut Window, cx: &mut App) -> [(Entity<TableState<TlsList>>, f32); 2] {
    let [protocols, ciphers] = NetworkConfig::supported();
    let mut list = |key, names, head, width: f32| {
        let delegate = TlsList::new(s, key, names, head, width);
        let table = cx.new(|cx| TableState::new(delegate, window, cx));
        flat_table::follow_selection(&table, cx);
        (table, width)
    };
    [list("tls.custom.protocols", protocols, "Protocol", 200.0), list("tls.custom.ciphers", ciphers, "Cipher", 430.0)]
}

pub fn tls(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-tls");
        let r = sp::radios(
            &s,
            "tls.protocols",
            "all",
            &["all", "default", "custom"],
            &[
                "Use all supported protocols and ciphers of the TLS library (OpenSSL)",
                "Use the default protocols and ciphers of the TLS library (OpenSSL)",
                "Use custom protocols and ciphers",
            ],
        );
        let custom = custom_tls(&s, window, cx);
        let shown = r.clone();
        let mut parts =
            vec![Part::with(|_, _| sections::caption("TLS trust")), Part::toggle(sp::check(&s, "tls.verifyUpstream", false, "Verify upstream TLS", cx)), Part::Gap(5.0)];
        parts.extend(r.parts());
        parts.push(Part::with(move |_, _| {
            if shown.selected() != Some(2) {
                return div().into_any_element();
            }
            div()
                .flex()
                .pt(px(4.))
                .pl(px(22.))
                .gap(px(10.))
                .children(custom.iter().map(|(t, w)| ui::table_box(flat_table::style(DataTable::new(t))).w(px(ui::wide(*w))).h(px(150.))))
                .into_any_element()
        }));
        parts.push(Part::Gap(5.0));
        parts.push(Part::with(|_, _| sections::caption("TLS negotiation workarounds")));
        parts.extend(checks(
            &s,
            &[
                ("tls.unsafeRenegotiation", false, "Allow unsafe renegotiation (required for some client certificates)"),
                ("tls.noSessionResume", false, "Disable TLS session resume"),
            ],
            cx,
        ));
        let rs = s.clone();
        // This wipes every tls.* key, the certificates' and the library's too.
        p.block(
            "TLS negotiation",
            Kind::Project,
            Some(
                "Use these settings to control the TLS protocols and ciphers that RustSuite uses when performing TLS negotiation with upstream \
                 servers. Use these settings with caution, as misconfiguration may break your outgoing TLS connections.",
            ),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "tls."))),
            parts,
        );

        let client = KeyedTable::new(
            "tls-client",
            &s,
            "tls.client.rows",
            &["Enabled", "Host", "Type", "Alias", "Subject", "Issuer", "Intermediate CA", "Key", "File", "Password"],
            150.0,
            &["Add", "Remove", "Up", "Down"],
            window,
            cx,
        )
        .hide("File", cx)
        .hide("Password", cx)
        .size(672.0, 150.0)
        .widths(&[48.0, 96.0, 36.0, 72.0, 119.0, 120.0, 119.0, 61.0], cx)
        .adder(|sink, window, cx| {
            let form = ClientForm::new(window, cx);
            add_client_certificate(form, Rc::new(Cell::new(Some(sink))), window, cx);
        })
        .into_entity(window, cx);
        p.block(
            "Client TLS certificates",
            Kind::Both,
            Some(
                "Use these settings to configure the client TLS certificates that RustSuite will use when a destination host requests one. You can \
                 configure multiple certificates, and specify the hosts for which each certificate should be used. When a host requests a client TLS \
                 certificate, RustSuite uses the first certificate in the list whose host configuration matches the name of the host being contacted.",
            ),
            None,
            vec![sp::override_row(&s, "tls.client.overrideProject", cx), Part::element(client)],
        );

        let server = KeyedTable::new("tls-server", &s, "tls.server.rows", &["Host", "Name", "Issuer", "Certificate"], 150.0, &[], window, cx)
            .hide("Certificate", cx)
            .size(540.0, 150.0)
            .widths(&[150.0, 190.0, 198.0], cx)
            .on_open(|row, window, cx| show_certificate(row.get(3).map_or("", String::as_str), window, cx))
            .into_entity(window, cx);
        let rs = s.clone();
        p.restore_mark().block(
            "Server TLS certificates",
            Kind::Project,
            Some("This panel shows a list of the unique TLS certificates received from web servers. Double-click an item to show the full details of the certificate."),
            Some(Rc::new(move |_, _| rs.remove("tls.server.rows"))),
            vec![Part::element(server)],
        );

        let ca = KeyedTable::new("tls-ca", &s, "tls.ca.rows", &["Name", "File"], 150.0, &["Add", "Remove"], window, cx)
            .hide("File", cx)
            .size(360.0, 150.0)
            .adder(add_ca_certificate)
            .into_entity(window, cx);
        p.block("Custom CA certificates", Kind::User, Some("Additional certificate authorities to trust when verifying upstream TLS."), None, vec![Part::element(ca)]);

        const LIBRARY: [(&str, bool, &str); 2] = [
            ("tls.java.unblockAlgorithms", true, "Enable algorithms blocked by the TLS library's security level (requires restart)"),
            ("tls.java.disableSni", false, "Disable the SNI extension (requires restart)"),
        ];
        p.block(
            "TLS library settings",
            Kind::User,
            Some("Low-level settings for the TLS library (OpenSSL). Both require a restart to take effect."),
            Some(set_defaults(&s, &LIBRARY)),
            checks(&s, &LIBRARY, cx),
        );
        p
    })
}

struct ClientForm {
    host: Entity<InputState>,
    file: Entity<InputState>,
    password: Entity<InputState>,
}

impl ClientForm {
    fn new(window: &mut Window, cx: &mut App) -> Rc<Self> {
        Rc::new(ClientForm {
            host: cx.new(|cx| ui::field_state("", window, cx)),
            file: cx.new(|cx| ui::field_state("", window, cx)),
            password: cx.new(|cx| ui::password_state("", window, cx)),
        })
    }
}

const CLIENT_HOST_LABEL: &str = "Destination host (leave blank for any host; * matches any sequence of characters):";

/// A file that cannot be read is said so and the question asked again.
fn add_client_certificate(form: Rc<ClientForm>, sink: Rc<Cell<Option<RowSink>>>, window: &mut Window, cx: &mut App) {
    let button_w = ui::text_width("Select file ...", ui::font_size(), true, cx) + 24.0;
    let content_w = ui::text_width(CLIENT_HOST_LABEL, ui::font_size(), false, cx).ceil().max(ui::columns_width(24, cx) + 5.0 + button_w);
    let body = form.clone();
    OptionDialog::new("Client TLS certificate").width(content_w + 20.0 + DIALOG_INSETS).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, _| {
            let f = body.clone();
            let pick = ui::button("client-cert-pick", "Select file ...").on_click(move |_, window, cx| {
                let mut fc = FileChooser::new();
                fc.set_file_filter(Some(FileFilter::extensions("PKCS#12 (*.p12, *.pfx)", &["p12", "pfx"])));
                let file = f.file.clone();
                fc.show_open_dialog(window, cx, move |chosen, window, cx| {
                    if let Some(path) = chosen {
                        let path = absolute(&path).to_string_lossy().into_owned();
                        file.update(cx, |s, cx| s.set_value(path, window, cx));
                    }
                });
            });
            div()
                .flex()
                .flex_col()
                .p(px(10.))
                .child(ui::label(CLIENT_HOST_LABEL))
                .child(ui::field(&body.host).id("client-cert-host"))
                .child(div().h(px(8.)))
                .child(ui::label("Certificate file (PKCS#12):"))
                .child(div().flex().items_center().gap(px(5.)).child(div().flex_1().child(ui::field(&body.file).id("client-cert-file"))).child(pick))
                .child(div().h(px(8.)))
                .child(ui::label("Password:"))
                .child(ui::field(&body.password).id("client-cert-password"))
                .into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let text = |e: &Entity<InputState>| e.read(cx).value().to_string();
            let (host, file, pw) = (text(&form.host).trim().to_string(), text(&form.file).trim().to_string(), text(&form.password));
            let (form, sink) = (form.clone(), sink.clone());
            window
                .spawn(cx, async move |cx| {
                    let (f, p) = (file.clone(), pw.clone());
                    let read = cx.background_executor().spawn(async move { NetworkConfig::describe_client_certificate(&f, Some(&p)) }).await;
                    let _ = cx.update(|window, cx| match read {
                        Ok(d) => {
                            if let Some(sink) = sink.take() {
                                let [alias, subject, issuer, intermediate, key] = d;
                                sink(vec!["true".into(), host, "PKCS12".into(), alias, subject, issuer, intermediate, key, file, pw], cx);
                            }
                        }
                        Err(e) => OptionDialog::new("Client TLS certificate").kind(DialogKind::Error).show(
                            window,
                            cx,
                            move |_, _| div().child(ui::text(format!("The certificate could not be read: {e}"))).into_any_element(),
                            move |_, window, cx| add_client_certificate(form.clone(), sink.clone(), window, cx),
                        ),
                    });
                })
                .detach();
        },
    );
}

fn add_ca_certificate(sink: RowSink, window: &mut Window, cx: &mut App) {
    let mut fc = FileChooser::new();
    fc.set_dialog_title("CA certificate (PEM or DER)");
    fc.show_open_dialog(window, cx, move |path, window, cx| {
        let Some(path) = path.map(|f| absolute(&f).to_string_lossy().into_owned()) else { return };
        window
            .spawn(cx, async move |cx| {
                let p = path.clone();
                let name = cx.background_executor().spawn(async move { NetworkConfig::ca_certificate_name(&p) }).await;
                let _ = cx.update(|window, cx| match name {
                    Ok(n) => sink(vec![n, path], cx),
                    Err(e) => ui::message_dialog(window, cx, DialogKind::Error, "Custom CA certificates", format!("The file is not a certificate: {e}")),
                });
            })
            .detach();
    });
}

fn show_certificate(base64: &str, window: &mut Window, cx: &mut App) {
    let text = NetworkConfig::certificate_details(base64).unwrap_or_else(|e| format!("The certificate could not be read: {e}"));
    let width = ui::mono_width(&"0".repeat(80), cx).ceil() + 14.0;
    let height = 12.0 * ui::font_height() + 6.0;
    let lines: Vec<SharedString> = text.lines().map(|l| SharedString::from(l.to_string())).collect();
    OptionDialog::new("Server TLS certificate").width(width + DIALOG_INSETS).show(
        window,
        cx,
        move |_, cx| {
            let p = palette();
            div()
                .id("server-certificate")
                .w(px(width))
                .h(px(height))
                .overflow_scroll()
                .border_1()
                .border_color(p.border)
                .bg(p.content)
                .p(px(3.))
                .mono_font(cx)
                .text_color(p.text)
                .children(lines.iter().map(|l| div().whitespace_nowrap().child(ui::text(l.clone()))))
                .into_any_element()
        },
        |_, _, _| {},
    );
}

pub fn http(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-http");
        let mut parts = vec![Part::text("When following redirections, understand the following types:"), Part::Gap(5.0)];
        parts.extend(checks(
            &s,
            &[
                ("http.redirect.3xx", true, "3xx status code with Location header"),
                ("http.redirect.refreshHeader", true, "Refresh header"),
                ("http.redirect.metaRefresh", true, "Meta refresh tag"),
                ("http.redirect.javascript", false, "JavaScript-driven"),
                ("http.redirect.anyLocation", false, "Any status code with Location header"),
            ],
            cx,
        ));
        let rs = s.clone();
        p.block(
            "Allowed redirect types",
            Kind::Project,
            Some("Use these settings to control the redirection types that RustSuite uses in situations where it is configured to follow redirections."),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "http.redirect."))),
            parts,
        );

        let streaming = cx.new(|cx| ScopeEditor::with_key(ctx, ctx.streaming_scope(), "http.streaming.advanced", true, window, cx));
        let mut parts = vec![
            Part::Text(
                "RustSuite handles streaming responses differently depending on the tool:\n\
                 \u{2022} Proxy passes these responses straight through to the client as data is received.\n\
                 \u{2022} Repeater updates the response panel in real time as data is received. You can set a timeout under Tools > Repeater > Streaming responses timeout.\n\
                 \u{2022} Other tools ignore streaming responses and close the connection."
                    .into(),
                1.0,
            ),
            Part::Gap(5.0),
            Part::element(streaming),
            Part::Gap(10.0),
        ];
        parts.extend(checks(
            &s,
            &[
                ("http.streaming.store", true, "Store streaming responses (may result in large temp files)"),
                ("http.streaming.stripChunked", true, "Strip chunked encoding metadata in streaming responses"),
                ("http.streaming.eventStream", true, "Treat responses with the text/event-stream MIME type as streaming"),
            ],
            cx,
        ));
        let rs = s.clone();
        p.block(
            "Streaming responses",
            Kind::Project,
            Some("Use these settings to specify which URLs return \"streaming\" responses, which do not terminate."),
            Some(Rc::new(move |_, _| clear_prefix(&rs, "http.streaming."))),
            parts,
        );

        /// Title, description and (key, default, text) checks.
        type Block = (&'static str, &'static str, &'static [(&'static str, bool, &'static str)]);
        const BLOCKS: [Block; 4] = [
            (
                "Status 100 response handling",
                "Controls how interim 100 Continue responses are handled.",
                &[("http.100.understand", true, "Understand 100 Continue responses"), ("http.100.remove", false, "Remove 100 Continue headers")],
            ),
            ("HTTP/1", "Connection reuse for HTTP/1.", &[("http.keepAlive", false, "Use keep-alive for HTTP/1 if the server supports it")]),
            ("HTTP/2", "Controls whether the tools use HTTP/2 with servers that offer it over TLS.", &[("http.http2", true, "Default to HTTP/2 if the server supports it")]),
            (
                "Response handling",
                "Controls how the tools handle response bodies and rendered pages.",
                &[("http.unpackGzip", true, "Unpack gzip / deflate in responses"), ("render.allowHttp", false, "Allow the renderer to make HTTP requests (for images, etc.)")],
            ),
        ];
        for (title, description, list) in BLOCKS {
            p.block(title, Kind::Project, Some(description), Some(set_defaults(&s, list)), checks(&s, list, cx));
        }
        p
    })
}
