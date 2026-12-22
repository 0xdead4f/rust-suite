//! The proxy listeners table. Starting and stopping a listener binds and closes sockets, so it runs
//! off the UI thread.

use std::sync::Arc;

use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::core::{Os, SuiteContext};
use rustsuite_core::proxy::{ProxyListener, ProxyServer};
use rustsuite_ui::bridge;
use rustsuite_ui::sections;
use rustsuite_ui::ui::{self, DialogKind, Growth};

use crate::settings_parts::{self, Cell, Rows};
use crate::{certificate_actions, listener_dialog};

const COLUMNS: [&str; 5] = ["Running", "Interface", "Redirect", "Certificate", "TLS Protocols"];
const WIDTHS: [f32; 5] = [60.0, 126.0, 160.0, 159.0, 213.0];
const TITLE: &str = "Proxy listeners";
const IMPORT_EXPORT: &str = "Import / export CA certificate";
const REGENERATE: &str = "Regenerate CA certificate";

pub struct ListenersPanel {
    ctx: Arc<SuiteContext>,
    server: Arc<ProxyServer>,
    table: Entity<TableState<Rows>>,
}

impl ListenersPanel {
    pub fn new(ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (count, cells, me) = (server.clone(), server.clone(), cx.entity().downgrade());
        let opener = me.clone();
        let rows = Rows::new(&COLUMNS, &WIDTHS, move || count.listeners().len(), move |r, c| cells.listeners().get(r).map_or(Cell::Text(String::new()), |l| cell(l, c)))
            .on_check(move |r, c, on, window, cx| {
                me.update(cx, |this, cx| this.set_value_at(r, c, on, window, cx)).ok();
            })
            .on_open(move |_, window, cx| {
                opener.update(cx, |this, cx| this.edit_selected(window, cx)).ok();
            });
        let table = rows.into_state(window, cx);
        let poster = bridge::connect(cx, |_: &mut Self, _: Vec<()>, cx| cx.notify());
        server.on_listeners_changed(Arc::new(move || poster.post(())));
        ListenersPanel { ctx: ctx.clone(), server: server.clone(), table }
    }

    pub fn add_listener(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (me, server) = (cx.entity().downgrade(), self.server.clone());
        let taken = move |port| server.listeners().iter().any(|x| x.port == port);
        listener_dialog::show(None, "Add proxy listener", window, cx, taken, move |l, window, cx| {
            me.update(cx, |this, cx| this.added(l, window, cx)).ok();
        });
    }

    fn added(&mut self, l: ProxyListener, window: &mut Window, cx: &mut Context<Self>) {
        let at = {
            let mut list = self.server.listeners();
            list.push(l.clone());
            list.len() - 1
        };
        self.start_or_say(l, window, cx);
        settings_parts::reselect(&self.table, Some(at), cx);
    }

    pub fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        let Some(current) = self.server.listeners().get(i).cloned() else { return };
        let (me, server) = (cx.entity().downgrade(), self.server.clone());
        let was = current.clone();
        let taken = move |port| server.listeners().iter().enumerate().any(|(j, x)| j != i && x.port == port);
        listener_dialog::show(Some(&current), "Edit proxy listener", window, cx, taken, move |edited, window, cx| {
            let current = was.clone();
            me.update(cx, |this, cx| this.edited(i, current, edited, window, cx)).ok();
        });
    }

    fn edited(&mut self, i: usize, mut current: ProxyListener, edited: ProxyListener, window: &mut Window, cx: &mut Context<Self>) {
        // Rebound, as the port or address may have changed. One that could not start is tried again:
        // the change is how the user puts it right.
        let was_running = current.running;
        let moved = current.port != edited.port || current.bind_host() != edited.bind_host() || current.bind != edited.bind;
        {
            let mut list = self.server.listeners();
            let Some(slot) = list.get_mut(i) else { return };
            *slot = edited.clone();
        }
        let server = self.server.clone();
        let mut l = edited;
        let label = l.interface_label();
        settings_parts::off_thread(
            window,
            cx,
            move || {
                server.stop(&mut current);
                (was_running || moved).then(|| server.start(&mut l))
            },
            move |ok, window, cx| {
                if ok == Some(false) {
                    say_failed(&label, window, cx);
                }
                cx.refresh_windows();
            },
        );
        settings_parts::reselect(&self.table, Some(i), cx);
    }

    pub fn remove_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = settings_parts::selected(&self.table, cx) else { return };
        let (removed, n) = {
            let mut list = self.server.listeners();
            if i >= list.len() {
                return;
            }
            let l = list.remove(i);
            (l, list.len())
        };
        let server = self.server.clone();
        let mut l = removed;
        settings_parts::off_thread(window, cx, move || server.stop(&mut l), |_, _, cx| cx.refresh_windows());
        settings_parts::reselect(&self.table, (n > 0).then(|| i.min(n - 1)), cx);
    }

    fn set_value_at(&mut self, r: usize, c: usize, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.server.listeners().get(r).cloned() else { return };
        if c == 0 {
            if on {
                self.start_or_say(l, window, cx);
            } else {
                let (server, mut l) = (self.server.clone(), l);
                settings_parts::off_thread(window, cx, move || server.stop(&mut l), |_, _, cx| cx.refresh_windows());
            }
            settings_parts::reselect(&self.table, None, cx);
        }
    }

    /// Starts the listener, and says why when it cannot start.
    fn start_or_say(&self, mut l: ProxyListener, window: &mut Window, cx: &mut Context<Self>) {
        let server = self.server.clone();
        let label = l.interface_label();
        settings_parts::off_thread(
            window,
            cx,
            move || server.start(&mut l),
            move |ok, window, cx| {
                if !ok {
                    say_failed(&label, window, cx);
                }
                cx.refresh_windows();
            },
        );
    }
}

fn say_failed(label: &str, window: &mut Window, cx: &mut App) {
    let reserved = if Os::WINDOWS { " Windows may also have reserved it: netsh interface ipv4 show excludedportrange protocol=tcp lists the reserved ranges." } else { "" };
    let text = format!("Failed to start proxy service on {label}. Check whether another service is already using this port.{reserved}");
    ui::message_dialog(window, cx, DialogKind::Error, TITLE, text);
}

fn cell(l: &ProxyListener, c: usize) -> Cell {
    match c {
        0 => Cell::Check(l.running),
        1 => Cell::Text(l.interface_label()),
        2 => Cell::Text(l.redirect_label()),
        3 => Cell::Text(l.cert_label()),
        _ => Cell::Text(l.tls_label()),
    }
}

impl Render for ListenersPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = settings_parts::sized_column(
            vec![
                ui::button_tip("listener-add", "Add", "Add a proxy listener").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add_listener(window, cx))),
                ui::button_tip("listener-edit", "Edit", "Edit the selected listener").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit_selected(window, cx))),
                ui::button_tip("listener-remove", "Remove", "Remove the selected listener")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.remove_selected(window, cx))),
            ],
            &["Add", "Edit", "Remove"],
            cx,
        );
        let (ctx, server) = (self.ctx.clone(), self.server.clone());
        let import_export = ui::sized(
            ui::button_tip("ca-import-export", IMPORT_EXPORT, "Export this installation's CA certificate, or import a CA store"),
            208.0,
            Growth::Text { text: IMPORT_EXPORT, bold: true },
            cx,
        )
        .on_click(move |_, window, cx| certificate_actions::import_export(&ctx, &server, window, cx));
        let (ctx, server) = (self.ctx.clone(), self.server.clone());
        let regenerate = ui::sized(
            ui::button_tip("ca-regenerate", REGENERATE, "Replace the CA certificate; clients that trusted the previous certificate must trust the new one"),
            187.0,
            Growth::Text { text: REGENERATE, bold: true },
            cx,
        )
        .on_click(move |_, window, cx| certificate_actions::regenerate(&ctx, &server, window, cx));
        let ca_row = div().flex().flex_none().child(import_export).child(div().flex_none().w(px(5.))).child(regenerate);
        sections::column(
            0.0,
            [
                sections::beside_table(buttons, settings_parts::table("listeners-table", &self.table, 720.0, 150.0)).into_any_element(),
                sections::gap(15.0).into_any_element(),
                sections::text(
                    "Each installation of RustSuite generates its own CA certificate that Proxy listeners can use when negotiating TLS connections. You can \
                     import or export this certificate for use in other tools or another installation of RustSuite.",
                )
                .into_any_element(),
                sections::gap(15.0).into_any_element(),
                ca_row.into_any_element(),
            ],
        )
        .w_full()
    }
}
