//! The message editor's right-click menu as a headless model: entries carry the [`EditorAction`]
//! they run, and [`MessageEditorModel::perform`] returns what is left for the UI to do.

use super::convert::Convert;
use super::editor_charset::TextCharset;
use super::keyed_table::io_message;
use super::message_actions::MessageActions;
use super::message_editor::MessageEditorModel;
use super::unbuilt::Unbuilt;
use crate::core::{BodyEncodingKind, Bytes, HttpMessage, HttpService, LogEntry, SuiteContext};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorMenuIcon {
    Sparkle,
    Swap,
    Scissors,
    Clipboard,
    Copy,
    Save,
}

impl EditorMenuIcon {
    pub fn for_label(label: &str) -> Option<EditorMenuIcon> {
        use EditorMenuIcon::*;
        Some(match label {
            MessageActions::ASK_AI | MessageActions::AI_SCAN => Sparkle,
            "Change request method" => Swap,
            "Cut" => Scissors,
            "Paste host / URL as request" | "Paste" | "Paste text from file" => Clipboard,
            "Copy" | "Copy prettified" | "Copy URL" | "Copy as curl command (bash)" | "Copy links in response" => Copy,
            "Save selected text to file" | "Save entire history" | "Save item" => Save,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuAccel {
    /// The platform's menu shortcut key (Cmd on macOS, Ctrl elsewhere) with this key.
    Mask(char),
    /// The keystroke bound to the action of this name, if any.
    Hotkey(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertKind {
    UrlDecode,
    UrlEncodeKey,
    UrlEncodeKeyU,
    UrlEncodeAll,
    UrlEncodeAllU,
    HtmlDecode,
    HtmlEncodeKey,
    HtmlEncodeAll,
    HtmlEncodeHex,
    Base64Decode,
    Base64Encode,
    Base64UrlDecode,
    Base64UrlEncode,
    ConstructJs,
    ConstructMssql,
    ConstructOracle,
    ConstructMysql,
}

impl ConvertKind {
    pub const GROUPS: [(&'static str, &'static [ConvertKind]); 5] = {
        use ConvertKind::*;
        [
            ("URL", &[UrlDecode, UrlEncodeKey, UrlEncodeKeyU, UrlEncodeAll, UrlEncodeAllU]),
            ("HTML", &[HtmlDecode, HtmlEncodeKey, HtmlEncodeAll, HtmlEncodeHex]),
            ("Base64", &[Base64Decode, Base64Encode]),
            ("Base64 URL", &[Base64UrlDecode, Base64UrlEncode]),
            ("Construct string", &[ConstructJs, ConstructMssql, ConstructOracle, ConstructMysql]),
        ]
    };

    pub fn label(self) -> &'static str {
        use ConvertKind::*;
        match self {
            UrlDecode => "URL-decode",
            UrlEncodeKey => "URL-encode key characters",
            UrlEncodeKeyU => "URL-encode key characters (Unicode)",
            UrlEncodeAll => "URL-encode all characters",
            UrlEncodeAllU => "URL-encode all characters (Unicode)",
            HtmlDecode => "HTML-decode",
            HtmlEncodeKey => "HTML-encode key characters",
            HtmlEncodeAll => "HTML-encode all characters (numeric entities)",
            HtmlEncodeHex => "HTML-encode all characters (hex entities)",
            Base64Decode => "Base64-decode",
            Base64Encode => "Base64-encode",
            Base64UrlDecode => "Base64 URL-decode",
            Base64UrlEncode => "Base64 URL-encode",
            ConstructJs => "Create string in JavaScript",
            ConstructMssql => "Create string in Microsoft SQL Server",
            ConstructOracle => "Create string in Oracle",
            ConstructMysql => "Create string in MySQL",
        }
    }

    /// The bytes that take the place of `s` in a message in `cs`; `None` for text that does not
    /// decode.
    pub fn apply(self, s: &str, cs: TextCharset) -> Option<Vec<u8>> {
        use ConvertKind::*;
        let own = || cs.encode(s);
        let text = match self {
            UrlDecode => return Some(Convert::url_decode(s, cs)),
            Base64Decode => return Convert::base64_decode(s),
            Base64UrlDecode => return Convert::base64_url_decode(s),
            UrlEncodeKey => Convert::url_encode(&own(), true),
            UrlEncodeKeyU => Convert::url_encode_key_u(s),
            UrlEncodeAll => Convert::url_encode(&own(), false),
            UrlEncodeAllU => Convert::url_encode_all_u(s),
            HtmlDecode => Convert::html_decode(s),
            HtmlEncodeKey => Convert::html_encode_key(s),
            HtmlEncodeAll => Convert::html_encode_all(s),
            HtmlEncodeHex => Convert::html_encode_hex(s),
            Base64Encode => STANDARD.encode(own()),
            Base64UrlEncode => URL_SAFE_NO_PAD.encode(own()),
            ConstructJs => Convert::construct_js(s),
            ConstructMssql => Convert::construct_mssql(s),
            ConstructOracle => Convert::construct_oracle(s),
            ConstructMysql => Convert::construct_mysql(s),
        };
        Some(cs.encode(&text))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditorAction {
    SendTo(String),
    OpenResponseInBrowser,
    /// Both items of "Request in browser".
    RequestInBrowser,
    ChangeRequestMethod,
    Cut,
    PasteUrlAsRequest,
    Copy,
    CopyPrettified,
    SaveSelectedText,
    Paste,
    PasteFromFile,
    ToggleUrlEncodeAsYouType,
    Convert(ConvertKind),
    ChangeBodyEncoding(BodyEncodingKind),
    SaveEntireHistory,
    CopyUrl,
    CopyAsCurl,
    CopyLinksInResponse,
    SaveItem,
    AddToSiteMap,
    Documentation,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EditorMenuItem {
    pub label: String,
    pub action: EditorAction,
    pub accel: Option<MenuAccel>,
    pub icon: Option<EditorMenuIcon>,
    /// `None` for a plain item.
    pub checked: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EditorMenuEntry {
    Separator,
    Item(EditorMenuItem),
    Submenu { label: String, enabled: bool, entries: Vec<EditorMenuEntry> },
}

impl EditorMenuEntry {
    pub fn item(label: impl Into<String>, action: EditorAction) -> EditorMenuEntry {
        EditorMenuEntry::Item(EditorMenuItem { label: label.into(), action, accel: None, icon: None, checked: None })
    }

    fn with_accel(label: &str, action: EditorAction, accel: MenuAccel) -> EditorMenuEntry {
        EditorMenuEntry::Item(EditorMenuItem { label: label.to_string(), action, accel: Some(accel), icon: None, checked: None })
    }

    fn sub(label: &str, entries: Vec<EditorMenuEntry>) -> EditorMenuEntry {
        EditorMenuEntry::Submenu { label: label.to_string(), enabled: true, entries }
    }

    pub fn label(&self) -> Option<&str> {
        match self {
            EditorMenuEntry::Separator => None,
            EditorMenuEntry::Item(i) => Some(&i.label),
            EditorMenuEntry::Submenu { label, .. } => Some(label),
        }
    }

    pub fn icon(&self) -> Option<EditorMenuIcon> {
        match self {
            EditorMenuEntry::Item(i) => i.icon,
            _ => None,
        }
    }
}

pub fn find_item<'a>(menu: &'a [EditorMenuEntry], label: &str) -> Option<&'a EditorMenuItem> {
    menu.iter().find_map(|e| match e {
        EditorMenuEntry::Item(i) if i.label == label => Some(i),
        _ => None,
    })
}

/// What the menu reads from outside the model, given fresh each time it is built or used.
#[derive(Clone, Debug, Default)]
pub struct EditorMenuEnv {
    pub selection: String,
    /// The message of the response editor this request editor is paired with.
    pub related_response: Option<HttpMessage>,
    /// What was sent there, which that response answers if one came: the request may have been edited since.
    pub answered: Option<(HttpService, HttpMessage)>,
    /// The history entry on show.
    pub entry: Option<Arc<LogEntry>>,
    /// The request on show is made up from a link to it.
    pub link: bool,
}

/// What the UI does after an action ran.
#[derive(Clone, Debug, PartialEq)]
pub enum EditorActionOutcome {
    Done,
    /// The model refilled the view shown: show the new text and tell the change listener.
    MessageChanged,
    Clipboard(String),
    /// Put these bytes of the message in place of the selection.
    ReplaceSelection(Vec<u8>),
    /// The toolkit's own cut or paste on the active text.
    Cut,
    Paste,
    Info {
        title: &'static str,
        text: String,
    },
    /// Pass the clipboard's text to [`MessageEditorModel::paste_url_as_request`].
    PasteUrlAsRequest,
    /// Ask where, then write these bytes.
    SaveSelectedText(Vec<u8>),
    /// Put a chosen file's bytes in place of the selection.
    PasteFromFile,
    SaveItem(Vec<u8>),
    SaveEntireHistory,
    OpenUrl(String),
    /// Nothing without a response; an error dialog when no proxy listener runs; else the response
    /// is staged under [`MessageActions::response_real_url`].
    OpenResponseInBrowser {
        service: Option<HttpService>,
        request: Option<HttpMessage>,
        response: Option<HttpMessage>,
    },
}

pub fn file_error_text(write: bool, err: &std::io::Error, path: &str) -> String {
    format!("Could not {} the file: {}", if write { "write" } else { "read" }, io_message(err, path.as_ref()))
}

struct MenuState<'a> {
    have_request: bool,
    have_message: bool,
    req: Option<&'a HttpMessage>,
    resp: Option<&'a HttpMessage>,
}

impl MessageEditorModel {
    fn menu_state<'a>(&'a self, env: &'a EditorMenuEnv) -> MenuState<'a> {
        let have_message = !self.message.raw().is_empty();
        let is_request = have_message && self.message.is_request();
        // A request pane offers what is done with the response too, once its pair holds one.
        let paired = env.related_response.as_ref().filter(|p| !p.raw().is_empty() && !p.is_request());
        MenuState {
            have_request: self.flags & Self::REQUEST != 0 || self.related_request.is_some(),
            have_message,
            req: if is_request { Some(&self.message) } else { self.related_request.as_ref() },
            resp: if have_message && !is_request { Some(&self.message) } else { paired },
        }
    }

    fn shows_request(&self, shown: &HttpMessage) -> bool {
        if self.flags & Self::REQUEST == 0 {
            return false;
        }
        if self.flags & Self::RESPONSE == 0 {
            return true;
        }
        shown.is_request()
    }

    pub fn build_menu(&self, env: &EditorMenuEnv) -> Vec<EditorMenuEntry> {
        use EditorAction as A;
        use EditorMenuEntry as E;
        let st = self.menu_state(env);
        let ctx = self.ctx.as_deref();
        let svc = self.service.as_ref();
        let mut menu: Vec<EditorMenuEntry> = Vec::new();

        // A sink is handed a service and a request; the agent takes whatever there is.
        let mut any_send = false;
        if let Some(c) = ctx {
            let sinks = c.sink_names();
            let mut ordered: Vec<String> =
                MessageActions::EXCHANGE.into_iter().chain(["intruder", "repeater"]).filter(|t| sinks.iter().any(|s| s == t)).map(str::to_string).collect();
            for t in &sinks {
                if !ordered.contains(t) {
                    ordered.push(t.clone());
                }
            }
            for t in ordered {
                let takes = match t.as_str() {
                    MessageActions::AGENT => st.have_message,
                    MessageActions::FINDINGS if env.link => false,
                    MessageActions::FINDINGS if self.sent(env).is_some() => st.req.is_some(),
                    MessageActions::SCANNER | MessageActions::FINDINGS => st.req.is_some() && svc.is_some_and(|s| !s.host().is_empty()),
                    _ => svc.is_some() && st.have_request,
                };
                if takes {
                    let label = MessageActions::send_label(&t);
                    menu.push(E::with_accel(&label, A::SendTo(t), MenuAccel::Hotkey(label.clone())));
                    any_send = true;
                }
            }
        }
        if any_send {
            menu.push(E::Separator);
        }

        let mut browser = false;
        if st.resp.is_some() && svc.is_some() {
            menu.push(E::item("Open response in browser", A::OpenResponseInBrowser));
            browser = true;
        }
        if st.req.is_some() && svc.is_some() {
            menu.push(E::sub("Request in browser", vec![E::item("In original session", A::RequestInBrowser), E::item("In current browser session", A::RequestInBrowser)]));
            browser = true;
        }
        if browser {
            menu.push(E::Separator);
        }

        let edits_request = self.flags & Self::REQUEST != 0 && self.editable;
        if edits_request {
            menu.push(E::item("Change request method", A::ChangeRequestMethod));
        }
        if self.editable {
            menu.push(E::with_accel("Cut", A::Cut, MenuAccel::Mask('X')));
        }
        if edits_request {
            menu.push(E::item("Paste host / URL as request", A::PasteUrlAsRequest));
        }
        menu.push(E::with_accel("Copy", A::Copy, MenuAccel::Mask('C')));
        if st.have_message {
            menu.push(E::with_accel("Copy prettified", A::CopyPrettified, MenuAccel::Hotkey("Copy prettified".to_string())));
        }
        menu.push(E::item("Save selected text to file", A::SaveSelectedText));
        if self.editable {
            menu.push(E::with_accel("Paste", A::Paste, MenuAccel::Mask('V')));
            menu.push(E::item("Paste text from file", A::PasteFromFile));
            menu.push(E::Item(EditorMenuItem {
                label: "URL-encode as you type".to_string(),
                action: A::ToggleUrlEncodeAsYouType,
                accel: None,
                icon: None,
                checked: Some(self.url_encode_as_you_type),
            }));
            let groups = ConvertKind::GROUPS.iter().map(|(label, kinds)| E::sub(label, kinds.iter().map(|k| E::item(k.label(), A::Convert(*k))).collect())).collect();
            menu.push(E::Submenu { label: "Convert selection".to_string(), enabled: !env.selection.is_empty(), entries: groups });
        }
        if edits_request {
            menu.push(E::sub(
                "Change body encoding",
                vec![
                    E::item("Form URL-encoded", A::ChangeBodyEncoding(BodyEncodingKind::Form)),
                    E::item("Multipart", A::ChangeBodyEncoding(BodyEncodingKind::Multipart)),
                    E::item("JSON", A::ChangeBodyEncoding(BodyEncodingKind::Json)),
                ],
            ));
        }
        menu.push(E::Separator);

        if self.history_saver {
            menu.push(E::item("Save entire history", A::SaveEntireHistory));
        }
        if svc.is_some() && st.have_message {
            menu.push(E::item("Copy URL", A::CopyUrl));
            if st.req.is_some() {
                menu.push(E::item("Copy as curl command (bash)", A::CopyAsCurl));
            }
        }
        if st.resp.is_some() && svc.is_some() {
            menu.push(E::item("Copy links in response", A::CopyLinksInResponse));
        }
        if st.have_message {
            menu.push(E::item("Save item", A::SaveItem));
        }
        if ctx.is_some() && svc.is_some() && st.req.is_some() {
            menu.push(E::Separator);
            menu.push(E::item("Add to site map", A::AddToSiteMap));
        }

        menu.push(E::Separator);
        menu.push(E::item("Message editor documentation", A::Documentation));
        if let Some(t) = &self.tool_docs {
            menu.push(E::item(format!("{t} documentation"), A::Documentation));
        }
        for e in &mut menu {
            if let E::Item(i) = e
                && let Some(icon) = EditorMenuIcon::for_label(&i.label)
            {
                i.icon = Some(icon);
            }
        }
        menu
    }

    /// What was sent last from an editor, which is not always the request it holds now, and what came back.
    fn sent<'a>(&self, env: &'a EditorMenuEnv) -> Option<(&'a HttpService, &'a HttpMessage, Option<&'a HttpMessage>)> {
        let (service, request) = env.answered.as_ref().filter(|_| self.editable)?;
        Some((service, request, env.related_response.as_ref().filter(|r| !r.raw().is_empty())))
    }

    /// Both halves of the exchange, then for "Ask AI" the selected text as a message of its own.
    fn hand_over(&self, tool: &str, ctx: &SuiteContext, env: &EditorMenuEnv) {
        match (&env.entry, self.sent(env)) {
            (Some(e), _) if !self.editable => ctx.send_entry(tool, e),
            // Only what took place shows a finding.
            (_, Some((service, request, response))) if tool == MessageActions::FINDINGS => ctx.send_to(tool, Some(service), Some(request), response, None),
            _ => {
                let st = self.menu_state(env);
                ctx.send_to(tool, self.service.as_ref(), st.req, st.resp, None);
            }
        }
        if tool == MessageActions::AGENT && !env.selection.is_empty() {
            let selected = HttpMessage::new(env.selection.as_bytes().to_vec());
            ctx.send_to(MessageActions::AGENT, None, None, Some(&selected), Some("Selected text"));
        }
    }

    /// Run a chosen item's action against the editor as it stands now.
    pub fn perform(&mut self, action: &EditorAction, env: &EditorMenuEnv) -> EditorActionOutcome {
        use EditorActionOutcome as O;
        match action {
            EditorAction::SendTo(t) => {
                let Some(ctx) = &self.ctx else { return O::Done };
                if MessageActions::EXCHANGE.contains(&t.as_str()) {
                    self.hand_over(t, ctx, env);
                    return O::Done;
                }
                let own = &self.message;
                let as_request = self.shows_request(own);
                let (req, resp) = if as_request { (Some(own), None) } else { (self.related_request.as_ref(), Some(own)) };
                ctx.send_to(t, self.service.as_ref(), req, resp, None);
                O::Done
            }
            EditorAction::OpenResponseInBrowser => {
                let is_request = self.message.is_request();
                O::OpenResponseInBrowser {
                    service: self.service.clone(),
                    request: self.related_request.clone().or_else(|| is_request.then(|| self.message.clone())),
                    response: if is_request { env.related_response.clone() } else { Some(self.message.clone()) },
                }
            }
            EditorAction::RequestInBrowser => {
                let st = self.menu_state(env);
                match MessageActions::request_in_browser(self.service.as_ref(), st.req) {
                    Ok(Some(url)) => O::OpenUrl(url),
                    Ok(None) => O::Done,
                    Err(text) => O::Info { title: MessageActions::REQUEST_IN_BROWSER_TITLE, text },
                }
            }
            EditorAction::ChangeRequestMethod => {
                self.toggle_method();
                O::MessageChanged
            }
            EditorAction::Cut => O::Cut,
            EditorAction::PasteUrlAsRequest => O::PasteUrlAsRequest,
            EditorAction::Copy => O::Clipboard(if env.selection.is_empty() { self.active_text_value() } else { env.selection.clone() }),
            EditorAction::CopyPrettified => O::Clipboard(self.prettified()),
            EditorAction::SaveSelectedText => O::SaveSelectedText(if env.selection.is_empty() { self.message.raw().to_vec() } else { self.charset().encode(&env.selection) }),
            EditorAction::Paste => O::Paste,
            EditorAction::PasteFromFile => O::PasteFromFile,
            EditorAction::ToggleUrlEncodeAsYouType => {
                self.url_encode_as_you_type = !self.url_encode_as_you_type;
                O::Done
            }
            EditorAction::Convert(kind) => {
                if env.selection.is_empty() {
                    return O::Done;
                }
                kind.apply(&env.selection, self.charset()).map_or(O::Done, O::ReplaceSelection)
            }
            EditorAction::ChangeBodyEncoding(kind) => {
                if self.change_body_encoding(*kind) {
                    O::MessageChanged
                } else {
                    O::Done
                }
            }
            EditorAction::SaveEntireHistory => O::SaveEntireHistory,
            EditorAction::CopyUrl => {
                let st = self.menu_state(env);
                let svc = self.service.as_ref().map(HttpService::url).unwrap_or_default();
                O::Clipboard(format!("{svc}{}", st.req.map(HttpMessage::request_target).unwrap_or_default()))
            }
            EditorAction::CopyAsCurl => {
                let st = self.menu_state(env);
                st.req.map_or(O::Done, |req| O::Clipboard(MessageActions::curl(self.service.as_ref(), req)))
            }
            EditorAction::CopyLinksInResponse => {
                let st = self.menu_state(env);
                let (Some(svc), Some(resp)) = (&self.service, st.resp) else { return O::Done };
                let base = format!("{}{}", svc.url(), st.req.map_or_else(|| "/".to_string(), HttpMessage::request_target));
                O::Clipboard(MessageActions::links_in(resp, &base))
            }
            EditorAction::SaveItem => {
                let st = self.menu_state(env);
                let mut out = Vec::new();
                if let Some(req) = st.req {
                    out.extend_from_slice(req.raw());
                }
                if st.req.is_some() && st.resp.is_some() {
                    out.extend_from_slice(&Bytes::bytes("\n\n"));
                }
                if let Some(resp) = st.resp {
                    out.extend_from_slice(resp.raw());
                }
                O::SaveItem(out)
            }
            EditorAction::AddToSiteMap => {
                let st = self.menu_state(env);
                MessageActions::add_to_site_map(self.ctx.as_deref(), self.service.as_ref(), st.req, st.resp);
                O::Done
            }
            EditorAction::Documentation => O::OpenUrl(format!("{}#readme", Unbuilt::PROJECT_URL)),
        }
    }

    pub fn perform_label(&mut self, label: &str, env: &EditorMenuEnv) -> Option<EditorActionOutcome> {
        let action = find_item(&self.build_menu(env), label)?.action.clone();
        Some(self.perform(&action, env))
    }
}
