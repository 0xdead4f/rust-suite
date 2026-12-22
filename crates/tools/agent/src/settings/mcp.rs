//! Settings > AI Agent > MCP: the servers whose tools the agent uses, and RustSuite's own.

use std::cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::config::{self, Server};
use rustsuite_core::agent::mcp_client::{self, Status};
use rustsuite_core::agent::mcp_token;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::ui::Prefs;
use rustsuite_ui::options_page::Part;
use rustsuite_ui::sections;
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected, table};
use rustsuite_ui::settings::settings_page::{Kind, SettingsPage, labelled};
use rustsuite_ui::ui::{self, ComboState, DialogKind, FormRow, OptionDialog, UiFont as _};

use super::{area, change, confirm_removal, form, lines, on_typed, web_address};
use crate::{Agent, MCP_ON, MCP_PORT, mcp_on, mcp_port};

const SERVERS: &str = "The agent can use the tools of these MCP servers. A server started here is a program with your full rights on this \
    computer, whatever its tools are set to: add only what you trust.";
const OWN: &str = "Lets Claude Code and other MCP clients on this computer use the tools set to Allow under Tools, and those that send requests \
    unless they are off, in scope only. A client needs the token in the setup command. RustSuite does not ask before it sends something for one: \
    set your client to ask.";
/// In the order of the form's list.
const KINDS: [&str; 2] = ["Program on this computer", "Server at an address"];

pub fn page(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let servers = cx.new(|cx| Servers::new(&agent.ctx, window, cx));
    let own = own(agent, window, cx);
    cx.new(|_| {
        let mut page = SettingsPage::new("agent-mcp");
        page.block("MCP servers", Kind::User, Some(SERVERS), None, vec![Part::with(move |_, _| div().w_full().child(servers.clone()))]);
        page.block("RustSuite as an MCP server", Kind::User, Some(OWN), None, own);
        page
    })
}

/// The server other programs use RustSuite through.
fn own(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Vec<Part> {
    let on = {
        let agent = agent.clone();
        Part::with(move |_, _| {
            let agent = agent.clone();
            ui::check("mcp-on", "Run the MCP server", mcp_on()).on_change(move |on, window, _| {
                Prefs::put(MCP_ON, Some(if on { "true" } else { "false" }));
                agent.apply();
                window.refresh();
            })
        })
    };
    let port = cx.new(|cx| ui::field_state(&mcp_port().to_string(), window, cx));
    let moved = agent.clone();
    // Not at each digit: the server moves when the number is whole.
    on_typed(&port, window, cx, move |text, cx| {
        if let Ok(n @ 1..) = text.parse::<u16>()
            && n != mcp_port()
        {
            Prefs::put(MCP_PORT, Some(&n.to_string()));
            moved.apply();
            cx.refresh_windows();
        }
        mcp_port().to_string()
    });
    let port = Part::with(move |_, _| labelled("Port:", vec![div().w(px(80.)).on_mouse_down_out(ui::end_typing(&port)).child(ui::field(&port).id("mcp-port")).into_any_element()]));
    let status = {
        let agent = agent.clone();
        Part::with(move |_, _| ui::label(&agent.status()))
    };
    let copy = {
        let ctx = agent.ctx.clone();
        Part::with(move |_, _| {
            let ctx = ctx.clone();
            ui::button_tip("mcp-copy", "Copy setup command", "Copy the command that adds this server, with its token, to Claude Code").on_click(move |_, _, cx| match mcp_token() {
                Ok(token) => cx.write_to_clipboard(ClipboardItem::new_string(format!(
                    "claude mcp add --transport http rustsuite http://127.0.0.1:{}/mcp --header \"Authorization: Bearer {token}\"",
                    mcp_port()
                ))),
                Err(e) => ctx.alert(crate::NAME, &format!("The MCP token could not be made: {e}")),
            })
        })
    };
    vec![on, port, status, copy]
}

struct Servers {
    ctx: Arc<SuiteContext>,
    table: Entity<TableState<Rows>>,
}

fn server(row: usize) -> Option<(String, Server)> {
    config::get().servers.iter().nth(row).map(|(name, server)| (name.clone(), server.clone()))
}

/// One word of a command line. One that could be misread is quoted, and what cannot be seen in it is written out.
fn word(w: &str) -> String {
    let plain = !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || r"-_./\:@%+=,~?&".contains(c));
    if plain { w.into() } else { format!("{w:?}") }
}

/// The whole command a server is started with.
fn command_line(command: &str, args: &[String]) -> String {
    std::iter::once(command).chain(args.iter().map(String::as_str)).map(word).collect::<Vec<_>>().join(" ")
}

fn cell(row: usize, column: usize) -> Option<Cell> {
    let (name, server) = server(row)?;
    Some(match column {
        0 => Cell::Check(!server.disabled),
        1 => Cell::Text(name),
        2 => Cell::Text(server.command.as_deref().map_or_else(|| server.url.unwrap_or_default(), |c| command_line(c, &server.args))),
        _ => Cell::Text(match mcp_client::status(&name) {
            Status::Off => "Off".into(),
            Status::Starting => "Starting...".into(),
            Status::Ready(1) => "Ready, 1 tool".into(),
            Status::Ready(n) => format!("Ready, {n} tools"),
            Status::Failed(_) => "Failed".into(),
        }),
    })
}

impl Servers {
    fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (switched, me) = (ctx.clone(), cx.entity().downgrade());
        let table = Rows::new(
            &["On", "Name", "Command or address", "Status"],
            &[40., 130., 350., 130.],
            || config::get().servers.len(),
            |r, c| cell(r, c).unwrap_or(Cell::Text(String::new())),
        )
        .on_check(move |r, _, on, _, cx| {
            let Some((name, _)) = server(r) else { return };
            let saved = change(&switched, cx, |c| {
                if let Some(server) = c.servers.get_mut(&name) {
                    server.disabled = !on;
                }
            });
            if saved.is_ok() {
                mcp_client::apply(&switched);
            }
        })
        .on_open(move |_, window, cx| {
            me.update(cx, |v, cx| v.edit(window, cx)).ok();
        })
        .into_state(window, cx);
        Servers { ctx: ctx.clone(), table }
    }

    fn selected(&self, cx: &App) -> Option<(String, Server)> {
        selected(&self.table, cx).and_then(server)
    }

    fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((name, server)) = self.selected(cx) {
            self.show(Form::new(Some(name), server, window, cx), window, cx);
        }
    }

    fn show(&mut self, fields: Form, window: &mut Window, cx: &mut Context<Self>) {
        let fields = Rc::new(fields);
        let (drawn, ctx, table) = (fields.clone(), self.ctx.clone(), self.table.clone());
        form(
            if fields.was.is_some() { "Edit MCP server" } else { "Add MCP server" },
            "Save",
            Rc::new(move |_, cx| drawn.draw(cx)),
            Rc::new(move |_, cx| {
                let (name, server) = fields.read(cx)?;
                change(&ctx, cx, |c| {
                    if let Some(was) = &fields.was {
                        c.servers.remove(was);
                    }
                    c.servers.insert(name.clone(), server);
                })?;
                mcp_client::apply(&ctx);
                reselect(&table, config::get().servers.keys().position(|n| *n == name), cx);
                Ok(())
            }),
            window,
            cx,
        );
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, _)) = self.selected(cx) else { return };
        let (ctx, table) = (self.ctx.clone(), self.table.clone());
        confirm_removal(format!("Remove {name}?"), window, cx, move |_, cx| {
            if change(&ctx, cx, |c| drop(c.servers.remove(&name))).is_ok() {
                mcp_client::apply(&ctx);
                reselect(&table, None, cx);
            }
        });
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx.new(|cx| TextareaState::new(window, cx));
        let (shown, ctx) = (text.clone(), self.ctx.clone());
        form(
            "Import MCP servers",
            "Continue",
            Rc::new(move |_, cx| {
                let note = ui::note("Paste a configuration from Claude Code, Claude Desktop, VS Code or Cursor. You see what it starts before anything is saved.", cx);
                div().flex().flex_col().gap(px(6.)).child(note).child(area("mcp-import-text", &shown, 220., cx)).into_any_element()
            }),
            Rc::new(move |window, cx| {
                let servers = mcp_client::import(&text.read(cx).value())?;
                confirm_import(&ctx, servers, window, cx);
                Ok(())
            }),
            window,
            cx,
        );
    }
}

/// Show what `servers` would start and reach, and save them only if the user agrees.
pub(super) fn confirm_import(ctx: &Arc<SuiteContext>, servers: BTreeMap<String, Server>, window: &mut Window, cx: &mut App) {
    let have = config::get();
    let title = if servers.len() == 1 { "Import 1 MCP server".into() } else { format!("Import {} MCP servers", servers.len()) };
    let programs = servers.values().any(|s| s.command.is_some() && !s.disabled);
    let shown: Vec<(String, Vec<String>)> = servers.iter().map(|(name, server)| (heading(name, server, have.servers.contains_key(name)), details(server))).collect();
    let ctx = ctx.clone();
    OptionDialog::new(title).width(ui::em(620.)).kind(DialogKind::Warning).buttons(&["Save and connect", "Cancel"]).default_button(1).show(
        window,
        cx,
        move |_, cx| {
            let warning = if programs { "These programs run with your full rights, now and each time RustSuite starts." } else { "Nothing is saved yet." };
            let servers = shown.iter().map(|(name, details)| {
                let details = details.iter().map(|d| div().mono_font(cx).child(ui::text(d.clone())));
                div().flex().flex_col().pt(px(10.)).child(div().bold_font().child(ui::text(name.clone()))).children(details)
            });
            div().id("mcp-import").max_h(px(ui::tall(360.))).overflow_y_scroll().child(ui::text(warning)).children(servers).into_any_element()
        },
        move |answer, window, cx| {
            if answer != Some(0) {
                return;
            }
            match change(&ctx, cx, |c| c.servers.extend(servers.clone())) {
                Ok(()) => mcp_client::apply(&ctx),
                Err(e) => ui::message_dialog(window, cx, DialogKind::Error, "Import MCP servers", e),
            }
        },
    );
}

fn heading(name: &str, server: &Server, replaces: bool) -> String {
    let off = if server.disabled { " (off)" } else { "" };
    let replaces = if replaces { ", in place of the one you have" } else { "" };
    format!("{}{off}{replaces}", word(name))
}

/// All a server is started or reached with. A variable can run code and a header can carry a key away, so their
/// values are shown too.
fn details(server: &Server) -> Vec<String> {
    let mut details = Vec::new();
    if let Some(command) = &server.command {
        details.push(format!("Runs: {}", command_line(command, &server.args)));
    }
    if let Some(folder) = &server.cwd {
        details.push(format!("In the folder: {}", word(folder)));
    }
    details.extend(server.env.iter().map(|(name, value)| format!("Environment variable: {}={}", word(name), word(value))));
    if let Some(url) = &server.url {
        details.push(format!("Connects to: {}", word(url)));
    }
    details.extend(server.headers.iter().map(|(name, value)| format!("Header: {}: {}", word(name), word(value))));
    details
}

impl Render for Servers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chosen = self.selected(cx);
        let none = chosen.is_none();
        let buttons = ui::same_size(
            vec![
                ui::button("server-add", "Add").on_click(cx.listener(|v, _: &ClickEvent, window, cx| {
                    let form = Form::new(None, Server::default(), window, cx);
                    v.show(form, window, cx);
                })),
                ui::button("server-edit", "Edit").disabled(none).on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit(window, cx))),
                ui::button("server-remove", "Remove").disabled(none).on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.remove(window, cx))),
                ui::button_tip("server-restart", "Restart", "Connect to the server afresh").disabled(chosen.as_ref().is_none_or(|(_, s)| s.disabled)).on_click(cx.listener(
                    |v, _: &ClickEvent, _, cx| {
                        if let Some((name, _)) = v.selected(cx) {
                            mcp_client::restart(&v.ctx, &name);
                            cx.notify();
                        }
                    },
                )),
                ui::button_tip("server-import", "Import", "Paste the servers of another program").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.import(window, cx))),
            ],
            cx,
        );
        let failed = chosen.and_then(|(name, _)| match mcp_client::status(&name) {
            Status::Failed(why) => Some(sections::text(&format!("{name} failed: {}", ui::truncate(&why, 2000)))),
            _ => None,
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sections::beside_table(ui::button_column(buttons), table("servers-table", &self.table, 652., ui::tall(170.))))
            .children(failed)
    }
}

struct Form {
    /// The name it had, unless it is being added.
    was: Option<String>,
    server: Server,
    on: cell::Cell<bool>,
    name: Entity<InputState>,
    kind: Entity<ComboState>,
    command: Entity<InputState>,
    args: Entity<TextareaState>,
    env: Entity<TextareaState>,
    folder: Entity<InputState>,
    url: Entity<InputState>,
    headers: Entity<TextareaState>,
}

/// Names and values, one on a line.
fn pairs(all: &BTreeMap<String, String>, between: &str) -> String {
    all.iter().map(|(name, value)| format!("{name}{between}{value}")).collect::<Vec<_>>().join("\n")
}

/// `old` while its text is as it was drawn: a value of several lines would not come back whole.
fn read_pairs(text: &str, between: &str, old: &BTreeMap<String, String>) -> Option<BTreeMap<String, String>> {
    if text == pairs(old, between) {
        return Some(old.clone());
    }
    let pair = |line: &String| line.split_once(between.trim()).map(|(name, value)| (name.trim().to_string(), value.trim().to_string())).filter(|(name, _)| !name.is_empty());
    lines(text).iter().map(pair).collect()
}

impl Form {
    fn new(was: Option<String>, server: Server, window: &mut Window, cx: &mut App) -> Self {
        let field = |text: Option<&str>, window: &mut Window, cx: &mut App| cx.new(|cx| ui::field_state(text.unwrap_or_default(), window, cx));
        let area = |text: String, window: &mut Window, cx: &mut App| cx.new(|cx| TextareaState::new(window, cx).default_value(text));
        Form {
            on: cell::Cell::new(!server.disabled),
            name: field(was.as_deref(), window, cx),
            kind: cx.new(|cx| ui::combo_state(KINDS, Some(usize::from(server.command.is_none() && server.url.is_some())), window, cx)),
            command: field(server.command.as_deref(), window, cx),
            args: area(server.args.join("\n"), window, cx),
            env: area(pairs(&server.env, "="), window, cx),
            folder: field(server.cwd.as_deref(), window, cx),
            url: field(server.url.as_deref(), window, cx),
            headers: area(pairs(&server.headers, ": "), window, cx),
            was,
            server,
        }
    }

    fn is_program(&self, cx: &App) -> bool {
        self.kind.read(cx).selected_value().is_none_or(|v| v.as_str() == KINDS[0])
    }

    fn draw(self: &Rc<Self>, cx: &App) -> AnyElement {
        let mut rows = vec![FormRow::new("Name:", ui::field(&self.name).id("server-name")), FormRow::new("Kind:", ui::combo(&self.kind))];
        if self.is_program(cx) {
            rows.push(FormRow::new("Program:", ui::field(&self.command).id("server-command")));
            rows.push(FormRow::new("Arguments:", area("server-args", &self.args, 80., cx)));
            rows.push(FormRow::new("", ui::note("One on a line, without quotes.", cx)));
            rows.push(FormRow::new("Environment:", area("server-env", &self.env, 60., cx)));
            rows.push(FormRow::new("", ui::note("NAME=value, one on a line.", cx)));
            rows.push(FormRow::new("Folder:", ui::field(&self.folder).id("server-folder")));
        } else {
            rows.push(FormRow::new("Address:", ui::field(&self.url).id("server-url")));
            rows.push(FormRow::new("Headers:", area("server-headers", &self.headers, 80., cx)));
            rows.push(FormRow::new("", ui::note("Name: value, one on a line.", cx)));
        }
        let form = self.clone();
        rows.push(FormRow::new(
            "",
            ui::check("server-on", "On", self.on.get()).on_change(move |on, window, _| {
                form.on.set(on);
                window.refresh();
            }),
        ));
        ui::form(rows, cx).into_any_element()
    }

    /// The server as the form has it, under its name.
    fn read(&self, cx: &App) -> Result<(String, Server), String> {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_string();
        let name = text(&self.name);
        if name.is_empty() {
            return Err("Give the server a name.".into());
        }
        if self.was.as_ref() != Some(&name) && config::get().servers.contains_key(&name) {
            return Err(format!("There is a server called {name} already."));
        }
        let old = &self.server;
        let mut server = Server { disabled: !self.on.get(), other: old.other.clone(), ..Server::default() };
        if self.is_program(cx) {
            let args = self.args.read(cx).value();
            server.command = Some(text(&self.command)).filter(|c| !c.is_empty());
            if server.command.is_none() {
                return Err("Enter the program to start.".into());
            }
            server.args = if args == old.args.join("\n") { old.args.clone() } else { lines(&args) };
            server.env = read_pairs(&self.env.read(cx).value(), "=", &old.env).ok_or("Write each environment variable as NAME=value.")?;
            server.cwd = Some(text(&self.folder)).filter(|f| !f.is_empty());
        } else {
            let url = text(&self.url);
            web_address(&url)?;
            server.kind = old.kind.clone().filter(|_| old.url.is_some());
            server.url = Some(url);
            server.headers = read_pairs(&self.headers.read(cx).value(), ": ", &old.headers).ok_or("Write each header as Name: value.")?;
        }
        Ok((name, server))
    }
}
