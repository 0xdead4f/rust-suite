//! Headless model of the request/response editor every tool shows. Offsets are UTF-8 byte offsets;
//! the Pretty text has LF line ends ([`Eol`] puts its own back), the Raw text keeps its CRs.

use super::convert::Convert;
use super::editor_charset::{Eol, TextCharset};
use super::editor_search::{TextRange, find_all, hover_decode};
use super::editor_syntax::{SyntaxRuns, syntax_runs};
use super::pretty_print::PrettyPrint;
use super::text::{esc_html, truncate};
use crate::core::{BodyEncoding, BodyEncodingKind, Bytes, HttpMessage, HttpService, LogEntry, Param, ParamType, Settings, SuiteContext, rooted, split_authority, split_url};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, LazyLock};

/// Which text view an action reads and writes: Raw under every view but Pretty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorText {
    #[default]
    Pretty,
    Raw,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockSide {
    Left,
    Right,
}

/// What a settings key that reaches every editor asks of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsEffect {
    Views,
    Inspector,
    Dock,
    Headers,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Highlights {
    pub text: EditorText,
    pub matches: Vec<TextRange>,
    pub label: String,
    pub select: Option<TextRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectorSection {
    pub title: &'static str,
    pub rows: Vec<[String; 2]>,
    /// Open as the user left it, else as the settings say.
    pub open: bool,
    /// Each row grows to show its whole value.
    pub wrap: bool,
    /// `Some(true)` when the start line names HTTP/2, `None` in a section without the Protocol toggle.
    pub protocol_http2: Option<bool>,
}

/// What the message has that its text in a view does not show, kept for when an undo brings that
/// text back.
struct Unseen {
    view: EditorText,
    /// The text, as its hash.
    text: u64,
    charset: TextCharset,
    ends: Vec<Eol>,
    hidden: Vec<(usize, String)>,
}

pub struct MessageEditorModel {
    pub(super) ctx: Option<Arc<SuiteContext>>,
    pub(super) flags: i32,
    pub(super) editable: bool,
    pub(super) message: HttpMessage,
    pub(super) service: Option<HttpService>,
    pub(super) related_request: Option<HttpMessage>,
    search: String,
    last_match_pos: Option<usize>,
    highlights: Highlights,
    views: Vec<&'static str>,
    view_wraps: Vec<bool>,
    selected: Option<usize>,
    view_signature: Option<String>,
    /// The charset the text on show was decoded in.
    charset: TextCharset,
    pretty: String,
    /// What each LF of the Pretty text stands for.
    ends: Vec<Eol>,
    pretty_rev: u64,
    pretty_numbers: Option<Vec<usize>>,
    pretty_runs: Option<SyntaxRuns>,
    /// The eye button: `None` follows the settings.
    hide_headers: Option<bool>,
    /// The header lines the Pretty text hides ([`hide_header_lines`]), put back on each edit.
    hidden: Vec<(usize, String)>,
    /// Since the last load, of the texts whose line ends or message an edit took away.
    unseen: Vec<Unseen>,
    /// The text just loaded replaces the one on show as an edit the user can undo.
    as_edit: bool,
    raw: String,
    raw_rev: u64,
    note: Option<String>,
    hide_when_empty: bool,
    pub(super) history_saver: bool,
    pub(super) tool_docs: Option<String>,
    pub(super) url_encode_as_you_type: bool,
    inspector_opened: HashMap<String, bool>,
    side_chosen: Option<DockSide>,
    inspector_decided: bool,
}

static SCRIPT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("(?is)<script.*?</script>").expect("static pattern"));
static LINK_TAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new("(?i)<link[^>]*>").expect("static pattern"));
static REMOTE_SRC: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)src[\t\n\x0B\x0C\r ]*=[\t\n\x0B\x0C\r ]*"https?://[^"]*""#).expect("static pattern"));

impl MessageEditorModel {
    pub const REQUEST: i32 = 1;
    pub const RESPONSE: i32 = 2;
    /// Above this many characters the message is shown without colouring or rendering.
    pub const MAX_DECORATE_CHARS: usize = 512 * 1024;
    /// A read-only Pretty view breaks lines longer than this into display lines.
    pub const MAX_DISPLAY_LINE_CHARS: i32 = 8 * 1024;
    /// A response editor at least this wide opens with its Inspector docked (900 beside a pair).
    pub const INSPECTOR_AUTO_OPEN_WIDTH: i32 = 820;

    pub const HELP_TITLE: &'static str = "Message editor";
    pub const HELP_TEXT: &'static str = "Pretty, Raw and Hex are views of the same message; edits can be made in any of them.\n\
        Search applies to the current view. Use the arrows to step through matches.";
    pub const READ_ONLY_TITLE: &'static str = "Inspector";
    pub const READ_ONLY_TEXT: &'static str = "This message is read-only. Send it to Repeater to edit it.";
    pub const NOT_A_URL_TITLE: &'static str = "Paste host / URL as request";
    pub const NOT_A_URL_TEXT: &'static str = "The clipboard does not hold a host or a URL.";
    pub const HIDDEN_REQUEST_HEADERS: [&'static str; 14] = [
        "accept",
        "accept-encoding",
        "accept-language",
        "if-modified-since",
        "if-none-match",
        "priority",
        "sec-ch-ua",
        "sec-ch-ua-mobile",
        "sec-ch-ua-platform",
        "sec-fetch-dest",
        "sec-fetch-mode",
        "sec-fetch-site",
        "sec-fetch-user",
        "upgrade-insecure-requests",
    ];
    pub const HIDDEN_RESPONSE_HEADERS: [&'static str; 22] = [
        "accept-ranges",
        "alt-svc",
        "cache-control",
        "cf-ray",
        "connection",
        "content-security-policy",
        "cross-origin-embedder-policy",
        "cross-origin-opener-policy",
        "cross-origin-resource-policy",
        "date",
        "etag",
        "expires",
        "last-modified",
        "nel",
        "report-to",
        "server",
        "strict-transport-security",
        "vary",
        "via",
        "x-content-type-options",
        "x-frame-options",
        "x-xss-protection",
    ];
    pub const SEARCH_TIP: &'static str = "search this message";
    /// Label and setting, each off by default.
    pub const SEARCH_OPTIONS: [(&'static str, &'static str); 3] =
        [("Case sensitive", "editor.search.caseSensitive"), ("Regex", "editor.search.regex"), ("Auto-scroll to match when text changes", "editor.search.autoScroll")];

    /// The settings watcher is the UI's to register (only when `ctx` is given).
    pub fn new(ctx: Option<Arc<SuiteContext>>, flags: i32, editable: bool) -> MessageEditorModel {
        let mut m = MessageEditorModel {
            ctx,
            flags,
            editable,
            message: HttpMessage::default(),
            service: None,
            related_request: None,
            search: String::new(),
            last_match_pos: None,
            highlights: Highlights { label: "0 highlights".to_string(), ..Highlights::default() },
            views: Vec::new(),
            view_wraps: Vec::new(),
            selected: None,
            view_signature: None,
            pretty: String::new(),
            charset: TextCharset::UTF8,
            ends: Vec::new(),
            pretty_rev: 0,
            pretty_numbers: None,
            pretty_runs: None,
            hide_headers: None,
            hidden: Vec::new(),
            unseen: Vec::new(),
            as_edit: false,
            raw: String::new(),
            raw_rev: 0,
            note: None,
            hide_when_empty: false,
            history_saver: false,
            tool_docs: None,
            url_encode_as_you_type: false,
            inspector_opened: HashMap::new(),
            side_chosen: None,
            inspector_decided: false,
        };
        m.apply_view_settings();
        m
    }

    /// An editor of both kinds is titled by what it shows.
    pub fn title(&self) -> &'static str {
        if self.flags & Self::RESPONSE != 0 && (self.flags & Self::REQUEST == 0 || self.shows_response()) { "Response" } else { "Request" }
    }

    pub fn flags(&self) -> i32 {
        self.flags
    }
    pub fn editable(&self) -> bool {
        self.editable
    }
    pub fn context(&self) -> Option<&Arc<SuiteContext>> {
        self.ctx.as_ref()
    }
    pub fn message(&self) -> &HttpMessage {
        &self.message
    }
    pub fn service(&self) -> Option<&HttpService> {
        self.service.as_ref()
    }
    pub fn bytes(&self) -> &[u8] {
        self.message.raw()
    }
    pub fn related_request(&self) -> Option<&HttpMessage> {
        self.related_request.as_ref()
    }

    pub(super) fn settings(&self) -> Option<&Arc<Settings>> {
        self.ctx.as_ref().map(|c| c.settings())
    }

    fn setting(&self, key: &str, def: bool) -> bool {
        self.settings().map_or(def, |s| s.get_bool(key, def))
    }

    /// Show `m` (an empty message for `None`), with the request it answers. Once laid out, the UI
    /// runs [`Self::scroll_to_first_match`].
    pub fn set_message(&mut self, svc: Option<HttpService>, m: Option<HttpMessage>, related: Option<HttpMessage>) {
        self.service = svc;
        self.message = m.unwrap_or_default();
        self.related_request = related;
        self.load_active_from_message();
    }

    /// Where the message goes now.
    pub fn set_service(&mut self, svc: HttpService) {
        self.service = Some(svc);
    }

    /// Another message in place of the one being edited, as one edit for the user to undo.
    pub fn replace_message(&mut self, svc: HttpService, m: HttpMessage) {
        self.service = Some(svc);
        self.rewrite(|old| {
            *old = m;
            true
        });
    }

    /// A copy, so edits never touch the record.
    pub fn show_request(&mut self, e: &LogEntry) {
        self.set_note(None);
        self.set_message(Some(e.service().clone()), Some(e.request().map(|r| r.copy()).unwrap_or_default()), None);
    }

    /// As [`Self::show_request`], with a note when the project holds less than the whole body.
    pub fn show_response(&mut self, e: &LogEntry) {
        self.set_message(Some(e.service().clone()), Some(e.response().map(|r| r.copy()).unwrap_or_default()), e.request().map(|r| (*r).clone()));
        self.set_note(e.body_note().as_deref());
    }

    pub fn set_note(&mut self, text: Option<&str>) {
        self.note = text.filter(|t| !t.is_empty()).map(str::to_string);
    }
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Show only the heading while the message is empty.
    pub fn set_hide_when_empty(&mut self, on: bool) {
        self.hide_when_empty = on;
    }
    pub fn views_visible(&self) -> bool {
        !self.hide_when_empty || !self.message.raw().is_empty()
    }

    pub fn charset(&self) -> TextCharset {
        self.charset
    }

    pub fn text_of(m: &HttpMessage) -> String {
        TextCharset::of(m).decode(m.raw())
    }

    /// What the Pretty view shows: a read-only message has its body pretty-printed and very long
    /// lines broken; an editable one is shown as it is, because its Pretty view is sent.
    pub fn pretty_text_of(&self, m: &HttpMessage) -> String {
        let text = Self::text_of(m);
        if self.editable {
            return text;
        }
        let shown = if self.setting("editor.display.prettyByDefault", true) {
            // Formatting is decoration only.
            catch_unwind(AssertUnwindSafe(|| PrettyPrint::message(&text, &m.content_type()))).unwrap_or_else(|_| text.clone())
        } else {
            text
        };
        PrettyPrint::wrap_long_lines(&shown, Self::MAX_DISPLAY_LINE_CHARS)
    }

    /// The message as the Pretty view would lay it out ("Copy prettified").
    pub fn prettified(&self) -> String {
        let text = Self::text_of(&self.message);
        catch_unwind(AssertUnwindSafe(|| PrettyPrint::message(&text, &self.message.content_type()))).unwrap_or(text)
    }

    fn view_prefix(&self) -> &'static str {
        if self.flags & Self::RESPONSE != 0 { "editor.response." } else { "editor.request." }
    }

    /// Offer the views the settings tick, in their order; Raw always. The chosen view is kept when
    /// it is still offered. True when the tabs changed.
    pub fn apply_view_settings(&mut self) -> bool {
        let prefix = self.view_prefix();
        let all: &[&'static str] = if self.flags & Self::RESPONSE != 0 { &Self::RESPONSE_VIEWS } else { &Self::REQUEST_VIEWS };
        let st = self.settings().cloned();
        let order = st.as_ref().map_or_else(|| all.to_vec(), |s| Self::ordered_names(s, &format!("{prefix}order"), all));
        let (mut shown, mut wraps, mut sig) = (Vec::new(), Vec::new(), String::new());
        for v in order {
            let def = Self::view_shown_by_default(v);
            let on = v == "Raw" || st.as_ref().map_or(def, |s| s.get_bool(&Self::view_key(prefix, v, "show"), def));
            let wrap = st.as_ref().is_some_and(|s| s.get_bool(&Self::view_key(prefix, v, "wrap"), false));
            if on {
                shown.push(v);
                wraps.push(wrap);
                sig.push_str(v);
                sig.push_str(if wrap { "+|" } else { "|" });
            }
        }
        if self.view_signature.as_deref() == Some(sig.as_str()) {
            return false;
        }
        self.view_signature = Some(sig);
        let was = self.selected_view();
        self.views = shown;
        self.view_wraps = wraps;
        let keep = was.and_then(|w| self.views.iter().position(|v| *v == w));
        self.selected = if self.views.is_empty() { None } else { Some(keep.unwrap_or(0)) };
        if was.is_some() {
            self.on_view_changed();
        }
        true
    }

    pub fn views(&self) -> &[&'static str] {
        &self.views
    }
    pub fn selected_view(&self) -> Option<&'static str> {
        self.selected.map(|i| self.views[i])
    }
    pub fn view_wrap(&self, view: &str) -> bool {
        self.views.iter().position(|v| *v == view).is_some_and(|i| self.view_wraps[i])
    }

    pub fn select_index(&mut self, index: usize) {
        if index < self.views.len() && self.selected != Some(index) {
            self.selected = Some(index);
            self.on_view_changed();
        }
    }

    /// Choose the tab titled `name`, or `name` capitalised; nothing when neither is offered.
    pub fn select_view(&mut self, name: &str) {
        let cap = capitalise(name);
        if let Some(i) = self.views.iter().position(|v| *v == name).or_else(|| self.views.iter().position(|v| *v == cap)) {
            self.select_index(i);
        }
    }

    pub fn active_text(&self) -> EditorText {
        if self.selected_view() == Some("Pretty") { EditorText::Pretty } else { EditorText::Raw }
    }

    pub fn pretty_text(&self) -> &str {
        &self.pretty
    }
    /// What the LF after each Pretty line stands for in the message.
    pub fn pretty_ends(&self) -> &[Eol] {
        &self.ends
    }
    /// Bumped each time the model loads a new Pretty text the UI must show (caret to 0).
    pub fn pretty_rev(&self) -> u64 {
        self.pretty_rev
    }
    /// The gutter's numbers for the Pretty lines (0: a line the formatting added); `None`
    /// numbers every line, as it does once an edit changes the line count.
    pub fn pretty_numbers(&self) -> Option<&[usize]> {
        self.pretty_numbers.as_deref()
    }
    /// `None` leaves the Pretty text in the default foreground (too long to colour).
    pub fn syntax(&self) -> Option<&SyntaxRuns> {
        self.pretty_runs.as_ref()
    }
    pub fn raw_text(&self) -> &str {
        &self.raw
    }
    /// Bumped each time the model loads a new Raw text the UI must show (caret to 0).
    pub fn raw_rev(&self) -> u64 {
        self.raw_rev
    }

    /// The active view's text, the Pretty text with its line ends put back.
    pub fn active_text_value(&self) -> String {
        self.source(self.active_text())
    }

    /// The message as text: what the view shows, with the line ends and header lines it does not.
    fn source(&self, view: EditorText) -> String {
        match view {
            EditorText::Pretty => restore_header_lines(&Eol::join(&self.pretty, &self.ends), &self.hidden),
            EditorText::Raw => self.raw.clone(),
        }
    }

    fn text(&self, view: EditorText) -> &str {
        match view {
            EditorText::Pretty => &self.pretty,
            EditorText::Raw => &self.raw,
        }
    }

    /// Lay the message out for Pretty; unless `anew`, a text already on show keeps its caret and
    /// its undos.
    fn load_pretty(&mut self, anew: bool) {
        self.charset = TextCharset::of(&self.message);
        let (text, source) = (self.pretty_text_of(&self.message), Self::text_of(&self.message));
        let (lf, mut ends) = Eol::split(&text);
        let numbers = PrettyPrint::source_lines(&source, &lf);
        if let Some(numbers) = &numbers {
            // A line end the formatting kept is the message's own.
            let own: Vec<Eol> = source.split('\n').map(|l| if l.ends_with('\r') { Eol::CrLf } else { Eol::Lf }).collect();
            for (end, next) in ends.iter_mut().zip(&numbers[1..]) {
                if let Some(e) = next.checked_sub(2).and_then(|i| own.get(i)) {
                    *end = *e;
                }
            }
        }
        let (kept, hidden) = self.hide(&Eol::join(&lf, &ends));
        let (shown, ends) = Eol::split(&kept);
        self.pretty_numbers = without_hidden(numbers, &hidden, LineGutter::lines(&lf));
        if anew || (&shown, &ends, &hidden) != (&self.pretty, &self.ends, &self.hidden) {
            (self.pretty, self.ends, self.hidden) = (shown, ends, hidden);
            self.unseen.retain(|u| u.view != EditorText::Pretty);
            self.pretty_rev += 1;
        }
        self.apply_syntax();
    }

    /// `text` without the header lines the eye hides, and those lines.
    fn hide(&self, text: &str) -> (String, Vec<(usize, String)>) {
        if !self.hides_headers() {
            return (text.to_string(), Vec::new());
        }
        let response = self.shows_response();
        let key = if response { "editor.hideResponseHeaders.list" } else { "editor.hideRequestHeaders.list" };
        let stored = self.settings().map(|s| s.get(key, "")).unwrap_or_default();
        let names: Vec<String> = if stored.trim().is_empty() {
            let defaults: &[&str] = if response { &Self::HIDDEN_RESPONSE_HEADERS } else { &Self::HIDDEN_REQUEST_HEADERS };
            defaults.iter().map(|h| h.to_string()).collect()
        } else {
            stored.split('\n').map(str::trim).filter(|h| !h.is_empty()).map(str::to_string).collect()
        };
        hide_header_lines(text, &names)
    }

    /// By the start line, else by the editor's kind.
    fn shows_response(&self) -> bool {
        if self.message.raw().is_empty() { self.flags & Self::REQUEST == 0 } else { !self.message.is_request() }
    }

    pub fn hides_headers(&self) -> bool {
        let key = if self.shows_response() { "editor.hideResponseHeaders" } else { "editor.hideRequestHeaders" };
        self.hide_headers.unwrap_or_else(|| self.setting(key, false))
    }

    pub fn toggle_hide_headers(&mut self) {
        self.hide_headers = Some(!self.hides_headers());
        if self.active_text() == EditorText::Pretty {
            self.load_active_from_message();
        }
    }

    pub fn apply_hidden_settings(&mut self) {
        if self.active_text() == EditorText::Pretty {
            self.on_view_changed();
        }
    }

    pub fn hidden_count(&self) -> usize {
        self.hidden.len()
    }

    /// As [`Self::load_pretty`].
    fn load_raw(&mut self, anew: bool) {
        self.charset = TextCharset::of(&self.message);
        let text = Self::text_of(&self.message);
        if anew || self.raw != text {
            self.raw = text;
            self.unseen.retain(|u| u.view != EditorText::Raw);
            self.raw_rev += 1;
        }
    }

    /// Fill only the view on screen; the other is filled when it is chosen.
    fn load_active_from_message(&mut self) {
        self.as_edit = false;
        match self.active_text() {
            EditorText::Pretty => self.load_pretty(true),
            EditorText::Raw => self.load_raw(true),
        }
        self.find_again();
    }

    /// Fill the chosen text view when it shows other than the message.
    fn on_view_changed(&mut self) {
        match self.selected_view() {
            Some("Pretty") => self.load_pretty(false),
            Some("Raw") => self.load_raw(false),
            _ => return,
        }
        self.find_again();
    }

    /// Change the message itself, by `change` (false: it did nothing), and show it. In a text view
    /// that is one edit, for the user to undo.
    fn rewrite(&mut self, change: impl FnOnce(&mut HttpMessage) -> bool) -> bool {
        self.remember(self.active_text());
        if !change(&mut self.message) {
            self.unseen.pop();
            return false;
        }
        let unseen = std::mem::take(&mut self.unseen);
        self.load_active_from_message();
        self.unseen = unseen;
        self.remember(self.active_text());
        self.as_edit = matches!(self.selected_view(), Some("Pretty" | "Raw"));
        true
    }

    /// Whether the text just loaded is to go into the view as an edit, with an undo; asked once a
    /// load.
    pub fn take_as_edit(&mut self) -> bool {
        std::mem::take(&mut self.as_edit)
    }

    fn remember(&mut self, view: EditorText) {
        let (text, ends, hidden) = match view {
            EditorText::Pretty => (hash(&self.pretty), self.ends.clone(), self.hidden.clone()),
            EditorText::Raw => (hash(&self.raw), Vec::new(), Vec::new()),
        };
        self.unseen.push(Unseen { view, text, charset: self.charset(), ends, hidden });
    }

    /// The user changed a text view; the message takes its text, encoded in its charset. The UI
    /// then tells everything following the message.
    pub fn on_edit(&mut self, view: EditorText, text: String) {
        match view {
            EditorText::Pretty if self.pretty != text => {
                let (edit, new) = changed(&self.pretty, &text);
                self.replacing(view, edit.start, edit.end, new);
            }
            EditorText::Pretty => {}
            EditorText::Raw => self.raw = text,
        }
        if self.message.raw().is_ascii() {
            // ASCII is the same in every charset, so one just typed in can take over; other bytes
            // the user did not touch stay as they are.
            self.charset = TextCharset::declared(&HttpMessage::new(self.source(view).into_bytes())).unwrap_or(TextCharset::UTF8);
        }
        let shown = if self.unseen.is_empty() { 0 } else { hash(self.text(view)) };
        if let Some(u) = self.unseen.iter().rfind(|u| u.view == view && u.text == shown) {
            self.charset = u.charset;
            if view == EditorText::Pretty {
                (self.ends, self.hidden) = (u.ends.clone(), u.hidden.clone());
            }
        }
        self.message.set_raw(self.charset.encode(&self.source(view)));
        if view == EditorText::Pretty {
            self.apply_syntax();
        }
        self.find_again();
    }

    /// Each edit the UI makes to a text view, told before [`Self::on_edit`]: bytes `start..old_end`
    /// replaced by `new`. The other lines keep their ends ([`line_end`] gives the new ones theirs),
    /// and an edit over the place of a hidden line takes that line away.
    pub fn replacing(&mut self, view: EditorText, start: usize, old_end: usize, new: &str) {
        if view != EditorText::Pretty || self.pretty.get(start..old_end).is_none() {
            return;
        }
        let (mut start, mut old_end, mut new) = (start, old_end, new);
        if (start, old_end) == (0, self.pretty.len()) {
            // An input method tells the word it put in as the whole text replaced.
            let (edit, word) = changed(&self.pretty, new);
            if !word.contains('\n') {
                (start, old_end, new) = (edit.start, edit.end, word);
            }
        }
        let rows = |s: &str| s.matches('\n').count();
        let (first, gone) = (rows(&self.pretty[..start]), rows(&self.pretty[start..old_end]));
        if gone > 0 {
            self.remember(view);
        }
        if !self.hidden.is_empty() {
            // Hidden lines are counted in the message's own lines, which a lone CR does not end.
            let own = |e: &Eol| *e != Eol::Cr;
            let delta = rows(new) as isize - self.ends[first..first + gone].iter().filter(|e| own(e)).count() as isize;
            let starts: Vec<usize> = std::iter::once(0).chain(self.pretty.match_indices('\n').zip(&self.ends).filter(|(_, e)| own(e)).map(|((i, _), _)| i + 1)).collect();
            let end = self.pretty.len();
            self.hidden.retain_mut(|(after, _)| {
                let at = starts.get(*after).copied().unwrap_or(end);
                if start < at && at < old_end {
                    return false;
                }
                if at >= old_end && at > start {
                    *after = (*after as isize + delta).max(1) as usize;
                }
                true
            });
        }
        self.pretty.replace_range(start..old_end, new);
        let before = &self.pretty[..start];
        let mut above = match before.rfind('\n') {
            Some(i) if !before[..i].ends_with('\r') => self.ends[first - 1],
            _ => Eol::CrLf,
        };
        let blank = blank_line(&self.pretty);
        let own = self.ends.get(first + gone).copied();
        let mut ends = Vec::new();
        for (k, (i, _)) in new.match_indices('\n').enumerate() {
            // A CR that came with the LF is in the text.
            let cr = self.pretty[..start + i].ends_with('\r');
            above = if cr { Eol::CrLf } else { line_end(first + k, blank, own, above) };
            ends.push(if cr { Eol::Lf } else { above });
        }
        self.ends.splice(first..first + gone, ends);
    }

    /// What the Enter key puts in place of `sel`: the Raw text has its line ends, the Pretty text an
    /// LF for each.
    pub fn typed_line_end(&self, view: EditorText, sel: Range<usize>) -> &'static str {
        if view == EditorText::Pretty {
            return "\n";
        }
        let (Some(before), Some(after)) = (self.raw.get(..sel.start), self.raw.get(sel.end..)) else { return "\n" };
        let end_at = |text: &str, lf: usize| if text[..lf].ends_with('\r') { Eol::CrLf } else { Eol::Lf };
        let above = before.rfind('\n').map_or(Eol::CrLf, |i| end_at(before, i));
        let own = after.find('\n').map(|i| end_at(after, i));
        line_end(before.matches('\n').count(), blank_line(&[before, after].concat()), own, above).as_str()
    }

    /// The text `data` is in the message's charset; `None` when it is not valid there.
    pub fn text_for(&self, data: &[u8]) -> Option<String> {
        let cs = self.charset();
        cs.is_valid(data).then(|| cs.decode(data))
    }

    /// Puts `data`, which no text in the message's charset stands for, in place of `sel` in the
    /// active text. Returns where the bytes end in that text as read anew, whose charset may have
    /// changed.
    pub fn replace_bytes(&mut self, sel: Range<usize>, data: &[u8]) -> Option<usize> {
        // A code point that is no character, to find the place again in the message's own text.
        const MARK: &str = "\u{FDD0}";
        let view = self.active_text();
        self.text(view).get(sel.clone())?;
        let cs = self.charset;
        let source = match view {
            EditorText::Pretty => {
                let (pretty, ends, hidden) = (self.pretty.clone(), self.ends.clone(), self.hidden.clone());
                self.replacing(view, sel.start, sel.end, MARK);
                let source = self.source(view);
                (self.pretty, self.ends, self.hidden) = (pretty, ends, hidden);
                source
            }
            EditorText::Raw => [&self.raw[..sel.start], MARK, &self.raw[sel.end..]].concat(),
        };
        let (before, after) = source.split_once(MARK)?;
        let (head, tail) = ([cs.encode(before), data.to_vec()].concat(), cs.encode(after));
        self.rewrite(|m| {
            m.set_raw([head.as_slice(), &tail].concat());
            true
        });
        let marked = [self.charset.decode(&head), MARK.into(), self.charset.decode(&tail)].concat();
        match view {
            EditorText::Pretty => Eol::lf(&self.hide(&marked).0).find(MARK),
            EditorText::Raw => marked.find(MARK),
        }
    }

    fn apply_syntax(&mut self) {
        let key = if self.flags & Self::REQUEST != 0 { "editor.display.highlightRequest" } else { "editor.display.highlightResponse" };
        let highlight = self.setting(key, true);
        self.pretty_runs = syntax_runs(&self.pretty, &self.message, highlight);
    }

    pub fn parts_rows(&self, view: &str) -> Vec<[String; 2]> {
        parts_rows(view, &self.message)
    }

    /// What the Render view shows without a browser: the body without its scripts, `<link>` tags and absolute `src`s, or
    /// as it is if it is said to be no page.
    pub fn render_html(&self) -> String {
        let body = TextCharset::body_text(&self.message);
        if body.len() > Self::MAX_DECORATE_CHARS {
            return format!("<html><body><i>Response too large to render inline ({} KB). Use the Raw view.</i></body></html>", body.len() / 1024);
        }
        if !self.message.content_type().is_empty() && !matches!(self.message.mime_type(), "HTML" | "XML") && !body.trim().is_empty() {
            return format!("<pre>{}</pre>", body.replace('&', "&amp;").replace('<', "&lt;"));
        }
        let body = SCRIPT.replace_all(&body, "");
        let body = LINK_TAG.replace_all(&body, "");
        let body = REMOTE_SRC.replace_all(&body, "");
        if body.trim().is_empty() { "<html><body><i>No HTML body to render.</i></body></html>".to_string() } else { body.into_owned() }
    }

    /// False when the text is not hex or the cell holds no byte.
    pub fn hex_commit(&mut self, row: usize, col: usize, text: &str) -> bool {
        let mut raw = self.message.raw().to_vec();
        if !super::hex_view::HexView::set_value_at(&mut raw, row, col, text) {
            return false;
        }
        self.message.set_raw(raw);
        true
    }

    pub fn search_text(&self) -> &str {
        &self.search
    }

    pub fn set_search_text(&mut self, term: &str) -> &Highlights {
        self.search = term.to_string();
        self.highlight_matches(0)
    }

    pub fn highlights(&self) -> &Highlights {
        &self.highlights
    }

    /// Always off without a context.
    pub fn search_option(&self, key: &str) -> bool {
        self.ctx.is_some() && self.setting(key, false)
    }

    /// Find the term in the active text; with a direction, step to the next (1) or previous (-1)
    /// match from the last one, wrapping round.
    pub fn highlight_matches(&mut self, direction: i32) -> &Highlights {
        self.find_again();
        let found = &self.highlights.matches;
        let n = found.len();
        if n > 0 && direction != 0 {
            let idx = self.last_match_pos.and_then(|p| found.iter().position(|m| m.0 == p)).map_or(-1, |i| i as i64);
            let idx = (idx + i64::from(direction)).rem_euclid(n as i64) as usize;
            self.last_match_pos = Some(found[idx].0);
            self.highlights.select = Some(found[idx]);
        } else if n > 0 {
            self.last_match_pos = Some(found[0].0);
        }
        // With no matches the last position is kept.
        &self.highlights
    }

    /// The matches in the text as it is now; the arrows go on from the same place.
    fn find_again(&mut self) {
        let text = self.active_text();
        let mut matches = Vec::new();
        if !self.search.is_empty() {
            let (cs, rx) = (self.search_option("editor.search.caseSensitive"), self.search_option("editor.search.regex"));
            matches = find_all(self.text(text), &self.search, cs, rx);
        }
        let n = matches.len();
        self.highlights = Highlights { text, matches, label: format!("{n}{}", if n == 1 { " highlight" } else { " highlights" }), select: None };
    }

    /// The offset to bring into view after a new message, without moving the caret or the focus.
    pub fn scroll_to_first_match(&mut self) -> Option<usize> {
        if self.ctx.is_none() || !self.setting("editor.search.autoScroll", false) || self.search.is_empty() {
            return None;
        }
        self.highlight_matches(0);
        self.last_match_pos.map(|p| p.min(self.text(self.active_text()).len()))
    }

    /// Put `term` in the search field and the caret at its first place, in any case.
    pub fn highlight(&mut self, term: Option<&str>) -> Option<usize> {
        let term = term.unwrap_or("");
        self.set_search_text(term);
        if term.is_empty() {
            return None;
        }
        find_all(self.text(self.active_text()), term, false, false).first().map(|m| m.0)
    }

    /// `n` counts UTF-16 units.
    pub fn selection_label(n: usize) -> String {
        if n > 0 { format!("Selection: {n} (0x{n:x})") } else { String::new() }
    }

    pub fn hides_decoded_on_hover(&self) -> bool {
        self.setting("editor.display.hideDecodedOnHover", false)
    }

    /// What the selection decodes to, shown while the pointer rests inside it.
    pub fn hover_tip(&self, selected: &str, pointer_inside: bool) -> Option<String> {
        if self.hides_decoded_on_hover() || selected.is_empty() || !pointer_inside {
            return None;
        }
        let decoded = hover_decode(Some(selected))?;
        Some(format!("<html><b>Decoded:</b> {}</html>", esc_html(&truncate(&decoded, 300))))
    }

    /// "URL-encode as you type": what a typed char goes in as, or `None` to type it as it is.
    pub fn encode_as_you_type(&self, ch: char, ctrl_alt_or_meta: bool) -> Option<String> {
        if !self.url_encode_as_you_type || !self.editable || ch < ' ' || ch == '\u{7f}' || ch == '\u{FFFF}' || ctrl_alt_or_meta {
            return None;
        }
        let s = ch.to_string();
        let enc = Convert::url_encode(&self.charset().encode(&s), true);
        (enc != s).then_some(enc)
    }

    /// `paired` is the request editor beside this response editor: its message and whether it is
    /// editable.
    pub fn inspector_sections(&self, paired: Option<(&HttpMessage, bool)>) -> Vec<InspectorSection> {
        let mut req = if self.message.is_request() { Some(&self.message) } else { self.related_request.as_ref() };
        // Beside a request editor, the request being edited is the one described.
        if let Some((pm, editable)) = paired
            && (editable || req.is_none_or(|r| r.raw().is_empty()) || self.message.raw().is_empty())
        {
            req = Some(pm);
        }
        let resp = if self.message.is_request() { None } else { Some(&self.message) };
        let list_empty = paired.is_some_and(|(_, editable)| editable);
        let st = self.settings();
        let have_req = req.filter(|r| !r.raw().is_empty());
        let have_resp = resp.filter(|r| !r.raw().is_empty());
        let params = have_req.map(HttpMessage::parameters).unwrap_or_default();
        let widgets = st.map_or_else(|| Self::INSPECTOR_WIDGETS.to_vec(), |s| Self::ordered_names(s, "inspector.order", &Self::INSPECTOR_WIDGETS));
        let mut out = Vec::new();
        for w in widgets {
            if st.is_some_and(|s| !s.get_bool(&Self::inspector_key(w, "show"), true)) {
                continue;
            }
            let rows = match (w, have_req, have_resp) {
                ("Request attributes", Some(r), _) => {
                    out.push(self.section(w, attribute_rows(r, true)));
                    continue;
                }
                ("Request query parameters", Some(_), _) => param_rows(&params, &[ParamType::Url]),
                ("Request body parameters", Some(_), _) => param_rows(&params, &BODY_PARAMS),
                ("Request cookies", Some(_), _) => param_rows(&params, &[ParamType::Cookie]),
                ("Request headers", Some(r), _) => header_rows(r),
                ("Response headers", _, Some(r)) => header_rows(r),
                _ => continue, // "Selection" renders nothing
            };
            // Beside an editable request every request section is listed, an empty one too.
            if !rows.is_empty() || (list_empty && w.starts_with("Request")) {
                out.push(self.section(w, rows));
            }
        }
        out
    }

    fn section(&self, title: &'static str, rows: Vec<[String; 2]>) -> InspectorSection {
        let st = self.settings();
        let open = self.inspector_opened.get(title).copied().unwrap_or_else(|| st.is_some_and(|s| s.get_bool(&Self::inspector_key(title, "open"), false)));
        InspectorSection {
            title,
            rows,
            open,
            wrap: st.is_some_and(|s| s.get_bool(&Self::inspector_key(title, "wrap"), false)),
            protocol_http2: (title == "Request attributes").then(|| self.message.start_line().contains("HTTP/2")),
        }
    }

    /// A section opened or closed by hand stays so while the message changes.
    pub fn set_inspector_open(&mut self, title: &str, open: bool) {
        self.inspector_opened.insert(title.to_string(), open);
    }

    /// `Err` holds the text of the dialog for a read-only message. Otherwise `name: value` goes in
    /// after the start line of the Raw view.
    pub fn inspector_add_row(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        if !self.editable {
            return Err(Self::READ_ONLY_TEXT);
        }
        if name.trim().is_empty() {
            return Ok(());
        }
        let line = format!("{}: {value}\r\n", name.trim());
        let rev = self.raw_rev;
        self.select_view("Raw");
        // An undo would bring back an older text than the one the view had to load.
        let as_edit = self.raw_rev == rev;
        let at = self.raw.find('\n').map_or(0, |i| i + 1);
        let mut text = self.raw.clone();
        text.insert_str(at, &line);
        self.raw_rev += 1;
        self.on_edit(EditorText::Raw, text);
        self.as_edit = as_edit;
        Ok(())
    }

    /// The edge picked on the panel's own heading, else the setting's.
    pub fn dock_side(&self) -> DockSide {
        if let Some(side) = self.side_chosen {
            return side;
        }
        if self.settings().is_some_and(|s| s.get("sidepanel.position", "right") == "left") { DockSide::Left } else { DockSide::Right }
    }

    pub fn set_side_chosen(&mut self, side: DockSide) {
        self.side_chosen = Some(side);
    }

    /// Decided once, the first time the editor is showing at least 300 wide. `room` is the editor's
    /// width, or the pair's when the dock stands beside a pair (`detached`).
    pub fn auto_open_inspector(&mut self, showing: bool, width: i32, room: i32, detached: bool, any_open: bool) -> bool {
        if self.inspector_decided || !showing || width < 300 {
            return false;
        }
        self.inspector_decided = true;
        if self.settings().is_some_and(|s| s.get("sidepanel.mode", "auto") == "collapsed") {
            return false;
        }
        room >= if detached { 900 } else { Self::INSPECTOR_AUTO_OPEN_WIDTH } && !any_open
    }

    /// What a changed settings key asks of every editor on that store.
    pub fn settings_effect(key: &str) -> Option<SettingsEffect> {
        if key.starts_with("editor.request.") || key.starts_with("editor.response.") {
            Some(SettingsEffect::Views)
        } else if key.starts_with("inspector.") {
            Some(SettingsEffect::Inspector)
        } else if key.starts_with("sidepanel.") {
            Some(SettingsEffect::Dock)
        } else if key.starts_with("editor.hide") {
            Some(SettingsEffect::Headers)
        } else {
            None
        }
    }

    pub fn set_history_saver(&mut self, on: bool) {
        self.history_saver = on;
    }
    pub fn set_tool_docs(&mut self, tool: Option<&str>) {
        self.tool_docs = tool.map(str::to_string);
    }

    /// GET becomes POST with the query as a form body; anything else becomes GET with the body as
    /// the query.
    pub fn toggle_method(&mut self) {
        self.rewrite(|m| {
            if "GET".eq_ignore_ascii_case(&m.method()) {
                let q = m.query();
                m.set_method("POST");
                let path = m.path();
                m.set_request_target(&path);
                m.set_body(&Bytes::bytes(&q));
                m.set_header("Content-Type", "application/x-www-form-urlencoded");
                m.update_content_length();
            } else {
                let body = m.body_text();
                m.set_method("GET");
                let mut target = m.path();
                if !body.trim().is_empty() {
                    target = format!("{target}?{body}");
                }
                m.set_request_target(&target);
                m.set_body(&[]);
                m.remove_header("Content-Type");
                m.remove_header("Content-Length");
            }
            true
        });
    }

    /// True when the body changed.
    pub fn change_body_encoding(&mut self, to: BodyEncodingKind) -> bool {
        self.rewrite(|m| BodyEncoding::convert(m, to, &BodyEncoding::new_boundary()))
    }

    /// The message becomes a GET for the clipboard's host or URL; returns its service. `Err` holds
    /// the text of the dialog when the text is neither.
    pub fn paste_url_as_request(&mut self, clipboard: &str) -> Result<Option<HttpService>, &'static str> {
        let text = clipboard.trim();
        let made = Self::request_for(Some(text)).ok_or(Self::NOT_A_URL_TEXT)?;
        let svc = HttpService::parse(&if text.contains("://") { text.to_string() } else { format!("http://{text}") });
        self.set_message(svc.clone(), Some(made), None);
        Ok(svc)
    }

    /// A plain GET for a host or an http(s) URL, or `None` for other text.
    pub fn request_for(text: Option<&str>) -> Option<HttpMessage> {
        let text = text?;
        if text.trim().is_empty() || text.bytes().any(|b| matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')) {
            return None;
        }
        let url = if text.contains("://") { text.to_string() } else { format!("http://{text}") };
        let (scheme, authority, rest) = split_url(&url)?;
        let tls = scheme.eq_ignore_ascii_case("https");
        if !tls && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        let (host, port) = split_authority(authority)?;
        let path = rooted(rest.split('#').next().unwrap_or(""));
        let host = match port {
            Some(port) if port != if tls { 443 } else { 80 } => format!("{host}:{port}"),
            _ => host.to_string(),
        };
        Some(HttpMessage::new(Bytes::bytes(&format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"))))
    }
}

impl MessageEditorModel {
    pub const REQUEST_VIEWS: [&'static str; 8] = ["Pretty", "Raw", "Hex", "Headers", "Query params", "Body params", "Cookies", "Attributes"];
    pub const RESPONSE_VIEWS: [&'static str; 5] = ["Pretty", "Raw", "Hex", "Render", "Headers"];
    pub const INSPECTOR_WIDGETS: [&'static str; 7] =
        ["Selection", "Request attributes", "Request query parameters", "Request body parameters", "Request cookies", "Request headers", "Response headers"];

    /// The stored `|`-joined order without unknown names and repeats; those it lacks come after, in
    /// default order.
    pub fn ordered_names(s: &Settings, key: &str, all: &[&'static str]) -> Vec<&'static str> {
        let mut out: Vec<&'static str> = Vec::new();
        for n in s.get(key, "").split('|') {
            if let Some(&known) = all.iter().find(|a| **a == n)
                && !out.contains(&known)
            {
                out.push(known);
            }
        }
        for &n in all {
            if !out.contains(&n) {
                out.push(n);
            }
        }
        out
    }

    pub fn view_key(prefix: &str, view: &str, what: &str) -> String {
        format!("{prefix}{}.{what}", view.to_lowercase().replace(' ', "-"))
    }

    pub fn inspector_key(widget: &str, what: &str) -> String {
        format!("inspector.{}.{what}", widget.to_lowercase().replace(' ', "-"))
    }

    pub fn view_shown_by_default(view: &str) -> bool {
        matches!(view, "Pretty" | "Raw" | "Hex" | "Render")
    }
}

/// Line numbering of the gutter: only `\n` ends a line.
pub struct LineGutter;

impl LineGutter {
    pub fn lines(text: &str) -> usize {
        text.bytes().filter(|&b| b == b'\n').count() + 1
    }

    /// 0 for none: `numbers` when it has one entry a line ([`MessageEditorModel::pretty_numbers`]),
    /// else `line + 1`.
    pub fn number(numbers: Option<&[usize]>, lines: usize, line: usize) -> usize {
        match numbers {
            Some(n) if n.len() == lines => n[line],
            _ => line + 1,
        }
    }

    /// How many digit cells wide the gutter is, at least 2.
    pub fn digits(numbers: Option<&[usize]>, lines: usize) -> usize {
        let highest = match numbers {
            Some(n) if n.len() == lines => n.iter().copied().fold(1, usize::max),
            _ => lines,
        };
        highest.to_string().len().max(2)
    }
}

/// `text` without its header lines named in `names` (any case), and the lines taken out, each
/// with how many kept lines stand before it. A folded line goes with the header it continues.
pub fn hide_header_lines(text: &str, names: &[String]) -> (String, Vec<(usize, String)>) {
    let (mut kept, mut hidden): (Vec<&str>, Vec<(usize, String)>) = (Vec::new(), Vec::new());
    let (mut head, mut hiding) = (true, false);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 && head {
            if line.is_empty() || line == "\r" {
                head = false;
            } else {
                hiding = if line.starts_with([' ', '\t']) { hiding } else { line.split_once(':').is_some_and(|(n, _)| names.iter().any(|h| h.eq_ignore_ascii_case(n.trim()))) };
                if hiding {
                    hidden.push((kept.len(), line.to_string()));
                    continue;
                }
            }
        }
        kept.push(line);
    }
    if hidden.is_empty() {
        return (text.to_string(), hidden);
    }
    (kept.join("\n"), hidden)
}

/// [`hide_header_lines`] undone on `shown`, edited or not: each hidden line goes back after as
/// many lines as stood before it, inside the header block.
pub fn restore_header_lines(shown: &str, hidden: &[(usize, String)]) -> String {
    if hidden.is_empty() {
        return shown.to_string();
    }
    let lines: Vec<&str> = shown.split('\n').collect();
    let head = blank_line(shown);
    let mut out: Vec<&str> = Vec::with_capacity(lines.len() + hidden.len());
    let mut rest = hidden.iter().peekable();
    for (i, line) in lines.iter().enumerate() {
        while let Some((_, h)) = rest.next_if(|(after, _)| i > 0 && (*after <= i || i == head)) {
            out.push(h);
        }
        out.push(line);
    }
    out.extend(rest.map(|(_, h)| h.as_str()));
    out.join("\n")
}

/// The row of the blank line that ends the head; past every row when there is none.
fn blank_line(text: &str) -> usize {
    text.split('\n').skip(1).position(|l| matches!(l, "" | "\r")).map_or(usize::MAX, |p| p + 1)
}

/// The end of a line break typed at `row`: CRLF in the head, whose last row is `blank`. In the body
/// the end of the line it splits (`own`); a line with no end yet ends as the body line `above`, or
/// in an LF on the first body line.
fn line_end(row: usize, blank: usize, own: Option<Eol>, above: Eol) -> Eol {
    match row.checked_sub(blank) {
        None | Some(0) => Eol::CrLf,
        Some(1) => own.unwrap_or(Eol::Lf),
        _ => own.unwrap_or(above),
    }
}

/// The one edit between two texts: the bytes of `old` it replaced, and what with.
fn changed<'a>(old: &str, new: &'a str) -> (Range<usize>, &'a str) {
    let same = |a: &mut dyn Iterator<Item = (char, char)>| a.take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
    let start = same(&mut old.chars().zip(new.chars()));
    let tail = same(&mut old[start..].chars().rev().zip(new[start..].chars().rev()));
    (start..old.len() - tail, &new[start..new.len() - tail])
}

fn hash(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Gutter numbers less those of the `hidden` lines; `None` numbers from 1.
fn without_hidden(numbers: Option<Vec<usize>>, hidden: &[(usize, String)], lines: usize) -> Option<Vec<usize>> {
    if hidden.is_empty() {
        return numbers;
    }
    let mut gone = hidden.iter().enumerate().map(|(k, (after, _))| after + k).peekable();
    let all = numbers.unwrap_or_else(|| (1..=lines).collect());
    Some(all.into_iter().enumerate().filter(|(i, _)| gone.next_if_eq(i).is_none()).map(|(_, n)| n).collect())
}

const CONTROL_LABELS: [&str; 32] = [
    "\\0", "\\x01", "\\x02", "\\x03", "\\x04", "\\x05", "\\x06", "\\x07", "\\x08", "\\t", "\\n", "\\x0b", "\\x0c", "\\r", "\\x0e", "\\x0f", "\\x10", "\\x11", "\\x12", "\\x13",
    "\\x14", "\\x15", "\\x16", "\\x17", "\\x18", "\\x19", "\\x1a", "\\x1b", "\\x1c", "\\x1d", "\\x1e", "\\x1f",
];

/// A text with each control char inside a line shown as its escape, and the offsets between the
/// two. Line ends are painted after their text ([`line_end_marks`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ControlView {
    pub text: String,
    /// Each escape: its char's offset in the text, its own offset in [`Self::text`], its length.
    labels: Vec<(usize, usize, usize)>,
}

impl ControlView {
    pub fn of(text: &str) -> Self {
        let b = text.as_bytes();
        let (mut shown, mut labels, mut from) = (String::with_capacity(text.len()), Vec::new(), 0);
        // Bytes below 0x20 are whole chars in UTF-8, so the slices stay on char boundaries.
        for (i, &c) in b.iter().enumerate() {
            if c < 0x20 && c != b'\n' && !(c == b'\r' && b.get(i + 1) == Some(&b'\n')) {
                shown.push_str(&text[from..i]);
                let label = CONTROL_LABELS[c as usize];
                labels.push((i, shown.len(), label.len()));
                shown.push_str(label);
                from = i + 1;
            }
        }
        shown.push_str(&text[from..]);
        ControlView { text: shown, labels }
    }

    /// Whether the editor shows the text as it is (no escapes).
    pub fn is_plain(&self) -> bool {
        self.labels.is_empty()
    }

    pub fn escapes(&self) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
        self.labels.iter().map(|&(_, d, len)| d..d + len)
    }

    pub fn to_shown(&self, at: usize) -> usize {
        match self.labels[..self.labels.partition_point(|l| l.0 < at)].last() {
            Some(&(m, d, len)) => d + len + (at - m - 1),
            None => at,
        }
    }

    /// Inside an escape it is its char's start, or its end when `up`.
    pub fn to_model(&self, at: usize, up: bool) -> usize {
        let i = self.labels.partition_point(|l| l.1 + l.2 <= at);
        if let Some(&(m, d, _)) = self.labels.get(i).filter(|l| l.1 < at) {
            return m + usize::from(up && at > d);
        }
        match i.checked_sub(1).map(|k| self.labels[k]) {
            Some((m, d, len)) => m + 1 + (at - d - len),
            None => at,
        }
    }
}

/// The marks painted after one line: a byte offset into `line` and what it reads. `lf` for a
/// line a `\n` ends, `eol` what that `\n` stands for.
pub fn line_end_marks(line: &str, lf: bool, eol: Eol) -> Vec<(usize, &'static str)> {
    let end = line.strip_suffix('\r').unwrap_or(line).len();
    let mut marks = Vec::new();
    if end < line.len() || (lf && eol != Eol::Lf) {
        marks.push((end, "\\r"));
    }
    if lf && eol != Eol::Cr {
        marks.push((end, "\\n"));
    }
    marks
}

/// The first char upper-cased where that is one char (`ß` stays).
pub(super) fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    let Some(f) = c.next() else { return String::new() };
    let mut up = f.to_uppercase();
    // ponytail: approximates the simple case mapping by the full one when that is one char.
    let first = match (up.next(), up.next()) {
        (Some(u), None) if f.len_utf16() == 1 && u.len_utf16() == 1 => u,
        _ => f,
    };
    std::iter::once(first).chain(c).collect()
}

pub fn attribute_rows(m: &HttpMessage, req: bool) -> Vec<[String; 2]> {
    if req {
        vec![["Method".to_string(), m.method()], ["Path".to_string(), m.path()]]
    } else {
        vec![["Status code".to_string(), m.status_code().to_string()], ["Status".to_string(), m.status_text()]]
    }
}

const BODY_PARAMS: [ParamType; 4] = [ParamType::Body, ParamType::Json, ParamType::Xml, ParamType::Multipart];

/// `Inspector.rows`: the parameters of the given kinds.
fn param_rows(params: &[Param], kinds: &[ParamType]) -> Vec<[String; 2]> {
    params.iter().filter(|p| kinds.contains(&p.kind())).map(|p| [p.name().to_string(), p.value().to_string()]).collect()
}

/// A line without a colon is all name.
pub fn header_rows(m: &HttpMessage) -> Vec<[String; 2]> {
    m.header_lines()
        .into_iter()
        .map(|line| match line.find(':') {
            None => [line, String::new()],
            Some(c) => [Bytes::trim(&line[..c]).to_string(), Bytes::trim(&line[c + 1..]).to_string()],
        })
        .collect()
}

pub fn parts_rows(view: &str, m: &HttpMessage) -> Vec<[String; 2]> {
    if m.raw().is_empty() {
        return Vec::new();
    }
    let req = m.is_request();
    match view {
        "Headers" => header_rows(m),
        "Query params" if req => param_rows(&m.parameters(), &[ParamType::Url]),
        "Body params" if req => param_rows(&m.parameters(), &BODY_PARAMS),
        "Cookies" if req => param_rows(&m.parameters(), &[ParamType::Cookie]),
        "Query params" | "Body params" | "Cookies" => Vec::new(),
        _ => attribute_rows(m, req),
    }
}

/// A form-decoded value (`+` a space, `%XX` runs as UTF-8), or the value itself when malformed.
pub fn drill_decode(value: &str) -> String {
    url_decoder_decode(value).unwrap_or_else(|| value.to_string())
}

fn url_decoder_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => {
                out.push(' ');
                i += 1;
            }
            b'%' => {
                let mut bytes = Vec::new();
                while i + 2 < b.len() && b[i] == b'%' {
                    let v = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| i32::from_str_radix(h, 16).ok()).filter(|v| *v >= 0)?;
                    bytes.push(v as u8);
                    i += 3;
                }
                // A trailing, incomplete escape such as "%x".
                if i < b.len() && b[i] == b'%' {
                    return None;
                }
                out.push_str(&String::from_utf8_lossy(&bytes));
            }
            _ => {
                let c = s[i..].chars().next()?;
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    Some(out)
}
