//! Adds or edits one proxy listener.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use rustsuite_core::core::Bytes;
use rustsuite_core::proxy::{LocalAddresses, ProxyListener, ProxyListenerBind, ProxyListenerCert};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::glyphs;
use rustsuite_ui::sections;
use rustsuite_ui::theme::flat_tabbed_pane::{FlatTab, FlatTabs};
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, ComboState, DialogKind, FormRow, OptionDialog};

use crate::settings_parts::DIALOG_INSETS;

const WIDTH: f32 = 700.0;
const HEIGHT: f32 = 430.0;

const TABS: [&str; 4] = ["Binding", "Request handling", "Certificate", "TLS Protocols"];
/// The protocols the field offers when the listener names none.
const SUGGESTED_PROTOCOLS: &str = "TLSv1.2, TLSv1.3";

struct Form {
    l: ProxyListener,
    tab: Cell<usize>,
    port: Entity<InputState>,
    bind: Cell<ProxyListenerBind>,
    addresses: Vec<String>,
    address: Entity<ComboState>,
    redirect_host: Entity<InputState>,
    redirect_port: Entity<InputState>,
    force_tls: Cell<bool>,
    cert: Cell<ProxyListenerCert>,
    cert_host: Entity<InputState>,
    cert_file: Entity<InputState>,
    cert_pass: Entity<InputState>,
    custom_protocols: Cell<bool>,
    protocols: Entity<InputState>,
}

type Taken = Rc<dyn Fn(i32) -> bool>;
type Done = Rc<dyn Fn(ProxyListener, &mut Window, &mut App)>;

/// `done` gets an edited copy on OK. `taken` says whether another listener has a port.
pub fn show(
    existing: Option<&ProxyListener>,
    title: &str,
    window: &mut Window,
    cx: &mut App,
    taken: impl Fn(i32) -> bool + 'static,
    done: impl Fn(ProxyListener, &mut Window, &mut App) + 'static,
) {
    let l = existing.cloned().unwrap_or_default();
    let addresses = LocalAddresses::all();
    let at = if l.bind_address.trim().is_empty() { None } else { addresses.iter().position(|a| *a == l.bind_address) };
    let at = at.or((!addresses.is_empty()).then_some(0));
    let custom = !l.tls_protocols.trim().is_empty();
    let field = |text: &str, window: &mut Window, cx: &mut App| cx.new(|cx| ui::field_state(text, window, cx));
    let f = Rc::new(Form {
        tab: Cell::new(0),
        port: field(&l.port.to_string(), window, cx),
        bind: Cell::new(l.bind),
        address: cx.new(|cx| ui::combo_state(addresses.clone(), at, window, cx)),
        addresses,
        redirect_host: field(&l.redirect_host, window, cx),
        redirect_port: field(&if l.redirect_port > 0 { l.redirect_port.to_string() } else { String::new() }, window, cx),
        force_tls: Cell::new(l.force_tls),
        cert: Cell::new(l.cert),
        cert_host: field(&l.cert_hostname, window, cx),
        cert_file: field(&l.cert_file, window, cx),
        cert_pass: cx.new(|cx| ui::password_state(&l.cert_password, window, cx)),
        custom_protocols: Cell::new(custom),
        protocols: field(if custom { &l.tls_protocols } else { SUGGESTED_PROTOCOLS }, window, cx),
        l,
    });
    ask(title.to_string(), f, Rc::new(taken), Rc::new(done), window, cx);
}

/// A port that cannot be used is refused with a message over the same form, so nothing typed is lost.
fn ask(title: String, f: Rc<Form>, taken: Taken, done: Done, window: &mut Window, cx: &mut App) {
    let (body, again) = (f.clone(), title.clone());
    OptionDialog::new(title).width(WIDTH + DIALOG_INSETS).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        move |_, cx| render(&body, cx).into_any_element(),
        move |a, window, cx| {
            if a != Some(0) {
                return;
            }
            let (f, title, taken, done) = (f.clone(), again.clone(), taken.clone(), done.clone());
            // Deferred until this dialog has gone: what follows may be another dialog.
            window.defer(cx, move |window, cx| match read(&f, &taken, cx) {
                Ok(l) => done(l, window, cx),
                Err(why) => {
                    ask(title.clone(), f, taken, done, window, cx);
                    ui::message_dialog(window, cx, DialogKind::Warning, title, why);
                }
            });
        },
    );
}

/// The error is what to tell the user.
fn read(f: &Form, taken: &Taken, cx: &App) -> Result<ProxyListener, String> {
    let text = |s: &Entity<InputState>| s.read(cx).value().to_string();
    let mut l = f.l.clone();
    let port = Bytes::trim(&text(&f.port)).parse::<i32>().ok().filter(|p| (1..=65535).contains(p));
    let port = port.ok_or("The port must be a number from 1 to 65535.")?;
    if taken(port) {
        return Err(format!("A listener already exists on port {port}."));
    }
    if port != l.port {
        l.port = port;
        l.moved_from = None;
    }
    l.bind = f.bind.get();
    l.bind_address = f.address.read(cx).selected_value().map(|v| v.to_string()).unwrap_or_default();
    l.redirect_host = Bytes::trim(&text(&f.redirect_host)).to_string();
    l.redirect_port = Bytes::trim(&text(&f.redirect_port)).parse::<i32>().unwrap_or(0);
    l.force_tls = f.force_tls.get();
    l.cert = f.cert.get();
    l.cert_hostname = Bytes::trim(&text(&f.cert_host)).to_string();
    l.cert_file = Bytes::trim(&text(&f.cert_file)).to_string();
    l.cert_password = text(&f.cert_pass);
    l.tls_protocols = if f.custom_protocols.get() { Bytes::trim(&text(&f.protocols)).to_string() } else { String::new() };
    Ok(l)
}

fn render(f: &Rc<Form>, cx: &mut App) -> Div {
    let at = f.tab.get();
    let tabs = FlatTabs::new("listener-tabs", TABS.iter().map(|t| FlatTab::new(*t)).collect(), at).on_select({
        let f = f.clone();
        move |i, window, _| {
            f.tab.set(i);
            window.refresh();
        }
    });
    let (description, body) = match at {
        0 => ("These settings control how RustSuite binds the proxy listener.", binding(f, cx)),
        1 => ("These settings control whether RustSuite redirects requests received by this listener.", handling(f, cx)),
        2 => ("These settings control the server TLS certificate that is presented to TLS clients.", certificate(f, cx)),
        _ => (
            "These settings control the TLS protocols that this proxy listener will use when performing TLS negotiation with the browser. If you are \
             experiencing problems with TLS negotiation, you can use these settings to request use of specific protocols.",
            protocols(f, cx),
        ),
    };
    div().w(px(WIDTH)).h(px(HEIGHT)).flex().flex_col().child(tabs).child(tab(description, body, cx))
}

fn tab(description: &str, body: Div, cx: &App) -> Div {
    let head =
        div().flex().items_start().gap(px(10.)).child(div().flex_none().child(glyphs::help(18.0, palette().icon))).child(div().flex_1().min_w_0().child(ui::note(description, cx)));
    div().flex().flex_col().gap(px(12.)).pt(px(14.)).pl(px(16.)).pb(px(14.)).pr(px(16.)).child(head).child(div().pl(px(28.)).child(body))
}

fn radio<T: Copy + PartialEq + 'static>(f: &Rc<Form>, id: &'static str, text: &str, cell: fn(&Form) -> &Cell<T>, value: T) -> ui::Check {
    let f = f.clone();
    ui::radio(id, text, cell(&f).get() == value).on_change(move |_, window, _| {
        cell(&f).set(value);
        window.refresh();
    })
}

fn tick(f: &Rc<Form>, id: &'static str, text: &str, cell: fn(&Form) -> &Cell<bool>) -> ui::Check {
    let f = f.clone();
    ui::check(id, text, cell(&f).get()).on_change(move |on, window, _| {
        cell(&f).set(on);
        window.refresh();
    })
}

fn field(state: &Entity<InputState>, id: &'static str, enabled: bool) -> AnyElement {
    if enabled { ui::field(state).id(id).into_any_element() } else { ui::disabled_field(state).id(id).into_any_element() }
}

fn binding(f: &Rc<Form>, cx: &App) -> Div {
    let specific = f.bind.get() == ProxyListenerBind::Specific;
    let items: Vec<&str> = f.addresses.iter().map(String::as_str).collect();
    let address = div().w(px(ui::combo_width(&items, cx))).child(ui::combo(&f.address).disabled(!specific));
    let bind = |id, text, value| radio(f, id, text, |f| &f.bind, value);
    let mut rows = vec![
        FormRow::natural("Bind to port:", ui::short_field(&f.port, cx).id("listener-port")),
        FormRow::natural("Bind to address:", bind("bind-loopback", "Loopback only", ProxyListenerBind::Loopback)),
        FormRow::natural("", bind("bind-all", "All interfaces", ProxyListenerBind::All)),
        FormRow::natural("", ui::row([bind("bind-specific", "Specific address:", ProxyListenerBind::Specific).into_any_element(), address.into_any_element()])),
    ];
    if f.bind.get() == ProxyListenerBind::All
        && let Some(note) = firewall_note(std::env::consts::OS)
    {
        rows.insert(3, FormRow::new("", ui::note(note, cx)));
    }
    div().child(ui::form(rows, cx))
}

/// What the system asks the first time a listener on all interfaces is reached from the network.
fn firewall_note(os: &str) -> Option<&'static str> {
    match os {
        "windows" => Some("Windows Defender Firewall asks whether RustSuite may accept connections from the network. Allow it for the networks other devices connect from."),
        "macos" => Some("When the macOS firewall is on, it asks whether RustSuite may accept incoming connections. Allow them for other devices to connect."),
        _ => None,
    }
}

fn handling(f: &Rc<Form>, cx: &App) -> Div {
    let rows = vec![
        FormRow::new("Redirect to host:", ui::field(&f.redirect_host).id("listener-redirect-host")),
        FormRow::natural("Redirect to port:", ui::short_field(&f.redirect_port, cx).id("listener-redirect-port")),
    ];
    div()
        .flex()
        .flex_col()
        .items_start()
        .child(div().w_full().child(ui::form(rows, cx)))
        .child(sections::gap(8.0))
        .child(tick(f, "listener-force-tls", "Force use of TLS", |f| &f.force_tls))
}

fn certificate(f: &Rc<Form>, cx: &App) -> Div {
    let named = f.cert.get() == ProxyListenerCert::SpecificHostname;
    let custom = f.cert.get() == ProxyListenerCert::Custom;
    let cert = |id, text, value| radio(f, id, text, |f| &f.cert, value);
    let file = f.cert_file.clone();
    let pick = ui::button_tip("listener-cert-pick", "Select file ...", "Choose a PKCS#12 file").disabled(!custom).on_click(move |_, window, cx| {
        let file = file.clone();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            if let Some(p) = path {
                // `getAbsolutePath()`.
                let path = std::path::absolute(&p).unwrap_or(p).display().to_string();
                file.update(cx, |s, cx| s.set_value(path, window, cx));
            }
        });
    });
    div().child(ui::form(
        vec![
            FormRow::spanning(cert("cert-self-signed", "Use a self-signed certificate", ProxyListenerCert::SelfSigned)),
            FormRow::spanning(cert("cert-per-host", "Generate CA-signed per-host certificates", ProxyListenerCert::PerHost)),
            FormRow::spanning(cert("cert-named", "Generate a CA-signed certificate with a specific hostname:", ProxyListenerCert::SpecificHostname)),
            FormRow::new("Hostname:", field(&f.cert_host, "listener-cert-host", named)),
            FormRow::spanning(cert("cert-custom", "Use a custom certificate (PKCS#12):", ProxyListenerCert::Custom)),
            FormRow::new("File:", ui::field_with(field(&f.cert_file, "listener-cert-file", custom), pick)),
            FormRow::new("Password:", field(&f.cert_pass, "listener-cert-password", custom)),
        ],
        cx,
    ))
}

fn protocols(f: &Rc<Form>, cx: &App) -> Div {
    let custom = f.custom_protocols.get();
    let choice = |id, text, value| radio(f, id, text, |f| &f.custom_protocols, value);
    let w = ui::columns_width(ui::FIELD_COLUMNS, cx);
    let form = ui::form(vec![FormRow::natural("Protocols:", div().w(px(w)).child(field(&f.protocols, "listener-protocols", custom)))], cx);
    div()
        .flex()
        .flex_col()
        .items_start()
        .child(choice("protocols-default", "Use the default protocols of the TLS library (OpenSSL)", false))
        .child(choice("protocols-custom", "Use custom protocols", true))
        .child(div().pl(px(22.)).pt(px(2.)).pb(px(2.)).child(form))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_firewall_is_named_where_it_asks() {
        assert!(super::firewall_note("windows").is_some_and(|n| n.starts_with("Windows Defender Firewall asks")));
        assert!(super::firewall_note("macos").is_some_and(|n| n.contains("macOS firewall")));
        assert_eq!(super::firewall_note("linux"), None, "its firewalls do not ask");
    }
}
