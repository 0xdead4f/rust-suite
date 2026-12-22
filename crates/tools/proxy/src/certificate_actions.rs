//! The CA certificate dialogs: export, import and regenerate. Each page opens the next from its
//! answer; "Back" returns to the first, which keeps its choice.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::{CertificateActions, CertificateAuthority, CertificateChoice, ProxyServer};
use rustsuite_ui::file_chooser::FileChooser;
use rustsuite_ui::sections;
use rustsuite_ui::ui::{self, DialogKind, FormRow, OptionDialog};

use crate::settings_parts::{self, DIALOG_INSETS};

const INTRO_WIDTH: f32 = 420.0;
const FILE_COLUMNS: usize = 30;
const PASSWORD_COLUMNS: usize = 24;

/// What the pages share: the authority, and the choice on the first page.
struct Flow {
    ctx: Arc<SuiteContext>,
    ca: Arc<CertificateAuthority>,
    chosen: Cell<Option<usize>>,
}

/// What is imported is checked first; a bad file is refused and the current authority stays.
pub fn import_export(ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut App) {
    let flow = Rc::new(Flow { ctx: ctx.clone(), ca: server.ca().clone(), chosen: Cell::new(None) });
    first_page(flow, window, cx);
}

fn next(flow: Rc<Flow>, choice: CertificateChoice, window: &mut Window, cx: &mut App) {
    match choice {
        CertificateChoice::ExportStore => store_password(flow, None, window, cx),
        CertificateChoice::ImportFiles => import_files(flow, None, window, cx),
        CertificateChoice::ImportStore => import_store(flow, None, window, cx),
        choice => export(flow, choice, String::new(), window, cx),
    }
}

fn first_page(flow: Rc<Flow>, window: &mut Window, cx: &mut App) {
    let body = flow.clone();
    OptionDialog::new(CertificateActions::TITLE).width(INTRO_WIDTH + DIALOG_INSETS).buttons(&CertificateActions::FIRST_PAGE_BUTTONS).show(
        window,
        cx,
        move |_, _| {
            let mut page = div().flex().flex_col().items_start().child(div().w(px(INTRO_WIDTH)).child(ui::text(CertificateActions::INTRO)));
            for (i, label) in CertificateActions::LABELS.iter().enumerate() {
                if i == 0 || i == 3 {
                    let head = if i == 0 { CertificateActions::EXPORT_HEADING } else { CertificateActions::IMPORT_HEADING };
                    page = page.child(sections::gap(12.0)).child(ui::bold(head)).child(sections::gap(4.0));
                }
                let flow = body.clone();
                page = page.child(ui::radio(("ca-choice", i), label, body.chosen.get() == Some(i)).on_change(move |_, window, _| {
                    flow.chosen.set(Some(i));
                    window.refresh();
                }));
            }
            page.into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let flow = flow.clone();
            // Deferred until this page has gone, or Enter would close the next one.
            window.defer(cx, move |window, cx| match flow.chosen.get().map(|i| CertificateChoice::ALL[i]) {
                None => first_page(flow, window, cx),
                Some(choice) => next(flow, choice, window, cx),
            });
        },
    );
}

fn say(kind: DialogKind, text: String, window: &mut Window, cx: &mut App, then: impl Fn(&mut Window, &mut App) + 'static) {
    let then = Rc::new(then);
    OptionDialog::new(CertificateActions::TITLE).kind(kind).show(
        window,
        cx,
        move |_, _| lines(&text).into_any_element(),
        move |_, window, cx| {
            let then = then.clone();
            window.defer(cx, move |window, cx| then(window, cx));
        },
    );
}

fn lines(text: &str) -> Div {
    div().flex().flex_col().children(text.split('\n').map(|l| div().min_h(px(ui::font_height())).child(ui::text(l.to_string()))))
}

fn failed(flow: Rc<Flow>, warning: String, window: &mut Window, cx: &mut App) {
    say(DialogKind::Warning, warning, window, cx, move |window, cx| first_page(flow.clone(), window, cx));
}

fn done(text: String, window: &mut Window, cx: &mut App) {
    ui::message_dialog(window, cx, DialogKind::Info, CertificateActions::TITLE, text);
}

fn export(flow: Rc<Flow>, choice: CertificateChoice, password: String, window: &mut Window, cx: &mut App) {
    let ca = flow.ca.clone();
    settings_parts::off_thread(
        window,
        cx,
        move || CertificateActions::export_bytes(&ca, choice, &password),
        move |r, window, cx| match r {
            Err(e) => failed(flow, CertificateActions::failure(choice, &e), window, cx),
            Ok(data) => save(flow, choice, data, window, cx),
        },
    );
}

fn save(flow: Rc<Flow>, choice: CertificateChoice, data: Vec<u8>, window: &mut Window, cx: &mut App) {
    let Some((name, what)) = choice.export_file() else { return };
    let mut fc = FileChooser::new();
    fc.set_selected_file(Some(PathBuf::from(name)));
    fc.show_save_dialog(window, cx, move |out, window, cx| {
        let Some(out) = out else {
            return first_page(flow, window, cx);
        };
        let ctx = flow.ctx.clone();
        settings_parts::off_thread(
            window,
            cx,
            move || CertificateActions::export(&ctx, &out, what, &data),
            move |r, window, cx| match r {
                Ok(text) => done(text, window, cx),
                Err(e) => failed(flow, CertificateActions::failure(choice, &e), window, cx),
            },
        );
    });
}

fn sized_field(state: &Entity<InputState>, id: &'static str, columns: usize, cx: &App) -> Div {
    div().w(px(ui::columns_width(columns, cx))).child(ui::field(state).id(id))
}

/// `password` is the page's field, kept while the page is shown again.
fn store_password(flow: Rc<Flow>, password: Option<Entity<InputState>>, window: &mut Window, cx: &mut App) {
    let password = password.unwrap_or_else(|| cx.new(|cx| ui::password_state("", window, cx)));
    let field = password.clone();
    OptionDialog::new(CertificateActions::TITLE).buttons(&CertificateActions::PAGE_BUTTONS).show(
        window,
        cx,
        move |_, cx| ui::form(vec![FormRow::new(CertificateActions::STORE_PASSWORD_LABEL, sized_field(&field, "ca-store-password", PASSWORD_COLUMNS, cx))], cx).into_any_element(),
        move |answer, window, cx| {
            let (flow, password) = (flow.clone(), password.clone());
            window.defer(cx, move |window, cx| {
                if answer != Some(0) {
                    return first_page(flow, window, cx);
                }
                let text = password.read(cx).value().to_string();
                match CertificateActions::check_store_password(&text) {
                    Some(warning) => say(DialogKind::Warning, warning.into(), window, cx, move |window, cx| store_password(flow.clone(), Some(password.clone()), window, cx)),
                    None => export(flow, CertificateChoice::ExportStore, text, window, cx),
                }
            });
        },
    );
}

fn file_row(id: &'static str, field: &Entity<InputState>, cx: &App) -> Div {
    let target = field.clone();
    let select = ui::button(format!("{id}-select"), CertificateActions::SELECT_FILE).on_click(move |_, window, cx| {
        let target = target.clone();
        FileChooser::new().show_open_dialog(window, cx, move |path, window, cx| {
            if let Some(p) = path {
                // `getPath()`.
                let path = p.display().to_string();
                target.update(cx, |s, cx| s.set_value(path, window, cx));
            }
        });
    });
    ui::field_with(sized_field(field, id, FILE_COLUMNS, cx), select)
}

fn files_width(cx: &App) -> f32 {
    let button = ui::button("measure", CertificateActions::SELECT_FILE).natural_width(cx);
    (ui::columns_width(FILE_COLUMNS, cx) + 6.0 + button + DIALOG_INSETS).max(ui::em(420.0))
}

type Pair = (Entity<InputState>, Entity<InputState>);

fn import_files(flow: Rc<Flow>, fields: Option<Pair>, window: &mut Window, cx: &mut App) {
    let fields = fields.unwrap_or_else(|| (cx.new(|cx| ui::field_state("", window, cx)), cx.new(|cx| ui::field_state("", window, cx))));
    let (cert, key) = fields.clone();
    OptionDialog::new(CertificateActions::TITLE).width(files_width(cx)).buttons(&CertificateActions::PAGE_BUTTONS).show(
        window,
        cx,
        move |_, cx| {
            let mut page = div().flex().flex_col().items_start();
            for (prompt, id, field) in [(CertificateActions::CERTIFICATE_FILE_PROMPT, "ca-cert-file", &cert), (CertificateActions::KEY_FILE_PROMPT, "ca-key-file", &key)] {
                page = page.child(ui::text(prompt)).child(sections::gap(4.0)).child(file_row(id, field, cx)).child(sections::gap(10.0));
            }
            page.into_any_element()
        },
        move |answer, window, cx| {
            let (flow, fields) = (flow.clone(), fields.clone());
            window.defer(cx, move |window, cx| {
                if answer != Some(0) {
                    return first_page(flow, window, cx);
                }
                let (cert, key) = (fields.0.read(cx).value().to_string(), fields.1.read(cx).value().to_string());
                if let Some(warning) = CertificateActions::check_files(&cert, &key) {
                    return say(DialogKind::Warning, warning.into(), window, cx, move |window, cx| import_files(flow.clone(), Some(fields.clone()), window, cx));
                }
                let (ctx, ca) = (flow.ctx.clone(), flow.ca.clone());
                settings_parts::off_thread(
                    window,
                    cx,
                    move || CertificateActions::import_files(&ctx, &ca, &cert, &key),
                    move |r, window, cx| match r {
                        Ok(text) => done(text, window, cx),
                        Err(e) => failed(flow, CertificateActions::failure(CertificateChoice::ImportFiles, &e), window, cx),
                    },
                );
            });
        },
    );
}

fn import_store(flow: Rc<Flow>, fields: Option<Pair>, window: &mut Window, cx: &mut App) {
    let fields = fields.unwrap_or_else(|| (cx.new(|cx| ui::field_state("", window, cx)), cx.new(|cx| ui::password_state("", window, cx))));
    let (file, password) = fields.clone();
    OptionDialog::new(CertificateActions::TITLE).width(files_width(cx)).buttons(&CertificateActions::PAGE_BUTTONS).show(
        window,
        cx,
        move |_, cx| {
            let pw = ui::form(vec![FormRow::new(CertificateActions::PASSWORD_LABEL, sized_field(&password, "ca-store-file-password", PASSWORD_COLUMNS, cx))], cx);
            div()
                .flex()
                .flex_col()
                .items_start()
                .child(ui::text(CertificateActions::STORE_FILE_PROMPT))
                .child(sections::gap(4.0))
                .child(file_row("ca-store-file", &file, cx))
                .child(sections::gap(8.0))
                .child(pw)
                .into_any_element()
        },
        move |answer, window, cx| {
            let (flow, fields) = (flow.clone(), fields.clone());
            window.defer(cx, move |window, cx| {
                if answer != Some(0) {
                    return first_page(flow, window, cx);
                }
                let (file, password) = (fields.0.read(cx).value().to_string(), fields.1.read(cx).value().to_string());
                if let Some(warning) = CertificateActions::check_store(&file, &password) {
                    return say(DialogKind::Warning, warning.into(), window, cx, move |window, cx| import_store(flow.clone(), Some(fields.clone()), window, cx));
                }
                let (ctx, ca) = (flow.ctx.clone(), flow.ca.clone());
                settings_parts::off_thread(
                    window,
                    cx,
                    move || CertificateActions::import_store(&ctx, &ca, &file, &password),
                    move |r, window, cx| match r {
                        Ok(text) => done(text, window, cx),
                        Err(e) => failed(flow, CertificateActions::failure(CertificateChoice::ImportStore, &e), window, cx),
                    },
                );
            });
        },
    );
}

/// Every client that trusted the old certificate stops trusting this proxy, so it is confirmed first.
pub fn regenerate(ctx: &Arc<SuiteContext>, server: &Arc<ProxyServer>, window: &mut Window, cx: &mut App) {
    let (ctx, server) = (ctx.clone(), server.clone());
    OptionDialog::new(CertificateActions::REGENERATE_TITLE).kind(DialogKind::Warning).buttons(&["OK", "Cancel"]).show(
        window,
        cx,
        |_, _| lines(CertificateActions::REGENERATE_CONFIRM).into_any_element(),
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            let (ctx, server) = (ctx.clone(), server.clone());
            window.defer(cx, move |window, cx| {
                settings_parts::off_thread(
                    window,
                    cx,
                    move || CertificateActions::regenerate(&ctx, &server),
                    |r, window, cx| {
                        let (kind, text) = match r {
                            Ok(text) => (DialogKind::Info, text),
                            Err(text) => (DialogKind::Warning, text),
                        };
                        ui::message_dialog(window, cx, kind, CertificateActions::REGENERATE_TITLE, text);
                    },
                );
            });
        },
    );
}
