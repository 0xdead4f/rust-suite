//! The main window, and the shell the tools reach.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use gpui_kit::base::{TestSupportExt as _, resizable_panel, v_resizable};
use gpui_kit::component::WindowExt as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::{Alert, Debug, HttpClient, Os, PlatformAuth, PlatformLogin, ProjectOptions, Settings, SuiteContext};
use rustsuite_core::proxy::ProxyServer;
use rustsuite_core::ui::{Main, MessageActions, UiScale, Unbuilt};
use rustsuite_ui::alerts_panel::AlertsPanel;
use rustsuite_ui::shell::{self, Shell};
use rustsuite_ui::tab_strip::tab_for_hotkey;
use rustsuite_ui::theme::flat_tabbed_pane::FlatTabs;
use rustsuite_ui::theme::{hex, palette};
use rustsuite_ui::ui::{self, FormRow, OptionDialog};
use rustsuite_ui::{Tab, ToolUi, about_dialog, app_icon, bridge, client_frame, glyphs, search_window, settings_dialog, tool_icons, windows};

use super::command_palette::{self, Closed, CommandPalette, Go};
use super::help;
use super::hotkeys::{self, DecreaseTextSize, FRAME_CONTEXT, IncreaseTextSize, OpenCommandPalette, OpenMenu, ResetTextSize};
use super::menus::{self, Entry, TopMenu};
use super::status_bar::StatusBar;
use super::title_bar::{self, OUTLINE, TitleBar};
use super::tool_row::{self, DOT, SCROLL_BUTTON, TAB_ROW_RESERVE, ToolRow, capitalise, plain_title};
use crate::project;

/// The icon strip's buttons, in order, "|" between them.
pub const TITLE_ACTIONS: &str = "ui.titleActions";

pub const EVENT_LOG: &str = "Event log";

/// The proxy's server, `None` while there is none.
pub type ProxyServerFn = Arc<dyn Fn() -> Option<Arc<ProxyServer>> + Send + Sync>;

/// Unknown names are left out, and a name given twice takes its last place. Unset, the strip has
/// Open browser and Open command palette.
pub fn title_actions(setting: &str) -> Vec<&'static str> {
    const KNOWN: [&str; 3] = ["Open browser", "Open command palette", "Open search window"];
    let names: Vec<&str> = if setting.is_empty() { vec![KNOWN[0], KNOWN[1]] } else { setting.split('|').collect() };
    let mut out: Vec<&'static str> = Vec::new();
    for n in names {
        if let Some(&k) = KNOWN.iter().find(|&&k| k == n) {
            out.retain(|&o| o != k);
            out.push(k);
        }
    }
    out
}

/// A tool's tabs under one inner tab row. A launcher tab opens Settings and the row stays where it
/// was.
pub struct InnerTabs {
    tabs: Vec<Tab>,
    selected: usize,
}

impl InnerTabs {
    pub fn new(tabs: Vec<Tab>) -> Self {
        InnerTabs { tabs, selected: 0 }
    }

    pub fn titles(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.title.to_string()).collect()
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.tabs.len() && i != self.selected {
            self.selected = i;
            cx.notify();
        }
    }

    pub fn select_title(&mut self, title: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| t.title == title) {
            self.select(i, cx);
        }
    }

    fn hotkey(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let shown: Vec<usize> = (0..self.tabs.len()).filter(|&i| self.tabs[i].launch.is_none()).collect();
        let at = shown.iter().position(|&i| i == self.selected).unwrap_or(0);
        let Some(to) = tab_for_hotkey(name, at, shown.len()) else { return false };
        self.select(shown[to], cx);
        true
    }

    fn choose(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(i)
            && !settings_dialog::launch(tab, window, cx)
        {
            self.select(i, cx);
        }
    }
}

impl Render for InnerTabs {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let strip = FlatTabs::new("inner-tabs", self.tabs.iter().map(settings_dialog::strip_tab).collect(), self.selected).on_select(move |i, window, cx| {
            let _ = this.update(cx, |t, cx| t.choose(i, window, cx));
        });
        div().size_full().flex().flex_col().bg(palette().bg).child(strip).child(div().flex_1().min_h_0().w_full().children(self.tabs.get(self.selected).map(|t| t.view.clone())))
    }
}

enum Page {
    Single(AnyView),
    /// A tool with several tabs, or `always_tabbed`.
    Inner(Entity<InnerTabs>),
}

impl Page {
    fn view(&self) -> AnyView {
        match self {
            Page::Single(v) => v.clone(),
            Page::Inner(e) => e.clone().into(),
        }
    }
}

struct MainTab {
    /// The tool's name and its unread dot.
    title: String,
    page: Page,
}

enum Heard {
    Sent(String),
    Alert,
}

pub struct SuiteFrame {
    ctx: Arc<SuiteContext>,
    tools: Vec<Box<dyn ToolUi>>,
    tabs: Vec<MainTab>,
    selected: Option<usize>,
    /// Kept apart so the shell can read it while the frame is updated.
    shown: Rc<RefCell<String>>,
    /// The first tab in view, on a row too narrow for them all.
    first_tab: usize,
    /// Bring the selected tab into view at the next draw.
    reveal: bool,
    menus: Rc<Vec<TopMenu>>,
    status: SharedString,
    events_tip: Option<SharedString>,
    alerts_panel: Entity<AlertsPanel>,
    bottom: Option<&'static str>,
    /// Counts the dock's openings, so each starts at the dock's first height.
    dock_opened: usize,
    palette: Option<(Entity<CommandPalette>, Subscription)>,
    /// Where the focus goes back to when the palette closes from its own keys.
    palette_return: Option<FocusHandle>,
    /// The console button as last drawn: the palette opens under it.
    palette_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    merged: bool,
    title: SharedString,
    proxy_server: ProxyServerFn,
    /// The text size this process runs at.
    scale: f64,
    focus: FocusHandle,
    /// Reaches the first menu, for F10.
    first_menu: FocusHandle,
    main_window: Option<AnyWindowHandle>,
}

impl SuiteFrame {
    /// Every tool is entered in the context before any is initialised, and all are initialised
    /// before the first gives its tabs.
    pub fn new(ctx: &Arc<SuiteContext>, tools: Vec<Box<dyn ToolUi>>, proxy_server: ProxyServerFn, window: &mut Window, cx: &mut Context<Self>) -> Self {
        for t in &tools {
            ctx.register_tool(t.module());
        }
        for t in &tools {
            t.module().init(ctx);
        }
        let settings = ctx.settings();
        let mut frame = SuiteFrame {
            ctx: ctx.clone(),
            tools: Vec::new(),
            tabs: Vec::new(),
            selected: None,
            shown: Rc::new(RefCell::new(String::new())),
            first_tab: 0,
            reveal: false,
            menus: Rc::new(Vec::new()),
            status: " ".into(),
            events_tip: None,
            alerts_panel: cx.new(|cx| AlertsPanel::new(ctx, window, cx)),
            bottom: None,
            dock_opened: 0,
            palette: None,
            palette_return: None,
            palette_anchor: Rc::new(Cell::new(None)),
            merged: windows::merged(settings),
            title: project::window_title(ctx).into(),
            proxy_server,
            scale: UiScale::desired(),
            focus: cx.focus_handle(),
            first_menu: cx.focus_handle(),
            main_window: None,
        };
        let mut tools = tools;
        for t in &mut tools {
            frame.install_tab(t, window, cx);
        }
        frame.tools = tools;
        frame.select_index(frame.home(), cx);
        frame.build_menus(cx);
        frame.listen(cx);
        // What had the focus may be on a page a hotkey has hidden; the window's keys need it in here.
        cx.on_focus_lost(window, |f, window, cx| window.focus(&f.focus, cx)).detach();
        frame
    }

    pub fn context(&self) -> &Arc<SuiteContext> {
        &self.ctx
    }

    pub fn menus(&self) -> Rc<Vec<TopMenu>> {
        self.menus.clone()
    }

    pub fn main_window(&self) -> Option<AnyWindowHandle> {
        self.main_window
    }

    pub fn tab_titles(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.title.clone()).collect()
    }

    /// Each tab's tool name and its inner tabs' titles, in tab order.
    pub fn tool_titles(&self, cx: &App) -> Vec<(String, Vec<String>)> {
        self.tabs
            .iter()
            .map(|t| {
                let inner = match &t.page {
                    Page::Inner(e) => e.read(cx).titles(),
                    Page::Single(_) => Vec::new(),
                };
                (plain_title(&t.title), inner)
            })
            .collect()
    }

    pub fn inner_tabs(&self, i: usize) -> Option<Entity<InnerTabs>> {
        match self.tabs.get(i).map(|t| &t.page) {
            Some(Page::Inner(e)) => Some(e.clone()),
            _ => None,
        }
    }

    pub fn bottom_showing(&self) -> Option<&'static str> {
        self.bottom
    }

    pub fn command_palette(&self) -> Option<Entity<CommandPalette>> {
        self.palette.as_ref().map(|(p, _)| p.clone())
    }

    pub fn selected_tool(&self) -> String {
        self.selected.map(|i| plain_title(&self.tabs[i].title)).unwrap_or_default()
    }

    pub fn select_tool(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.index_of_tool(name) {
            self.select_index(i, cx);
        }
    }

    pub fn select_tab(&mut self, tool: &str, tab: &str, cx: &mut Context<Self>) {
        let Some(i) = self.index_of_tool(tool) else { return };
        self.select_index(i, cx);
        if let Some(inner) = self.inner_tabs(i) {
            inner.update(cx, |t, cx| t.select_title(tab, cx));
        }
    }

    pub fn select_index(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.tabs.len() && self.selected != Some(i) {
            self.selected = Some(i);
            self.selection_changed(cx);
        }
    }

    pub fn go_to(&mut self, i: usize, inner: Option<usize>, cx: &mut Context<Self>) {
        self.select_index(i, cx);
        if let (Some(j), Some(e)) = (inner, self.inner_tabs(i)) {
            e.update(cx, |t, cx| t.select(j, cx));
        }
    }

    fn selection_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.clear_badge(i);
        }
        *self.shown.borrow_mut() = self.selected_tool();
        self.reveal = true;
        cx.notify();
    }

    fn index_of_tool(&self, name: &str) -> Option<usize> {
        self.tabs.iter().position(|t| plain_title(&t.title) == name)
    }

    pub fn badge_tool(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(i) = self.index_of_tool(name) else { return };
        if Some(i) == self.selected || self.tabs[i].title.ends_with(DOT) {
            return;
        }
        self.tabs[i].title.push_str(DOT);
        cx.notify();
    }

    fn clear_badge(&mut self, i: usize) {
        if let Some(t) = self.tabs.get(i)
            && t.title.ends_with(DOT)
        {
            self.tabs[i].title = plain_title(&t.title);
        }
    }

    fn install_tab(&mut self, tool: &mut Box<dyn ToolUi>, window: &mut Window, cx: &mut Context<Self>) {
        let name = tool.module().name();
        let mut tabs = tool.tabs(window, cx);
        let page = if tabs.len() == 1 && !tool.always_tabbed() { Page::Single(tabs.remove(0).view) } else { Page::Inner(cx.new(|_| InnerTabs::new(tabs))) };
        self.tabs.push(MainTab { title: name, page });
        if self.selected.is_none() {
            self.selected = Some(0);
            self.selection_changed(cx);
        }
    }

    /// Open the dock on `name`, switch it to `name`, or close it when it already shows `name`.
    pub fn toggle_bottom(&mut self, name: &'static str, cx: &mut Context<Self>) {
        if self.bottom == Some(name) {
            self.bottom = None;
        } else {
            self.bottom = Some(name);
            self.dock_opened += 1;
        }
        cx.notify();
    }

    pub fn restore_default_layout(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.bottom {
            self.toggle_bottom(name, cx);
        }
        self.select_index(self.home(), cx);
    }

    /// The tab the window opens on: the first one, after the agent's.
    fn home(&self) -> usize {
        self.tabs.iter().position(|t| plain_title(&t.title) != MessageActions::AGENT).unwrap_or(0)
    }

    pub fn relaunch_scaled(&mut self, scale: f64, window: &mut Window, cx: &mut Context<Self>) {
        if (UiScale::clamp(scale) - self.scale).abs() < 0.001 {
            return;
        }
        let ctx = self.ctx.clone();
        let restart = move |_: &mut Window, _: &mut App| crate::app::restart(&ctx, scale);
        project::restart::ask(window, cx, &self.ctx, "the new text size", restart, |_, _| {});
    }

    /// A hotkey action no menu or text field carries out; false when nothing here does either.
    pub fn hotkey(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if window.has_active_dialog(cx) {
            return false;
        }
        if name == "Open command palette" {
            self.open_palette(window, cx);
            return true;
        }
        let front = self.selected;
        let inner = front.and_then(|i| self.inner_tabs(i));
        if inner.as_ref().is_some_and(|t| t.update(cx, |t, cx| t.hotkey(name, cx))) {
            return true;
        }
        let shown = inner.map_or(0, |t| t.read(cx).selected());
        self.tools.iter().enumerate().any(|(i, t)| t.hotkey(name, (front == Some(i)).then_some(shown), window, cx))
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            return;
        }
        let entries = command_palette::entries(&self.tool_titles(cx), Some(self.ctx.settings()));
        self.palette_return = window.focused(cx);
        let palette = cx.new(|cx| CommandPalette::new(entries, window, cx));
        let sub = cx.subscribe_in(&palette, window, |this, palette, e: &Closed, window, cx| {
            // Closed by the focus leaving, the focus stays where it went.
            let had_focus = palette.read(cx).field().read(cx).focus_handle(cx).is_focused(window);
            this.palette = None;
            let back = this.palette_return.take();
            if had_focus {
                window.focus(&back.unwrap_or_else(|| this.focus.clone()), cx);
            }
            cx.notify();
            if let Some(go) = e.0.clone() {
                this.run(go, window, cx);
            }
        });
        self.palette = Some((palette, sub));
        cx.notify();
    }

    fn run(&mut self, go: Go, window: &mut Window, cx: &mut Context<Self>) {
        match go {
            Go::Tool { tool, sub } => match sub {
                Some(sub) => self.select_tab(&tool, &sub, cx),
                None => self.select_tool(&tool, cx),
            },
            Go::Settings(path) => settings_dialog::open(Some(window), Some(&path), cx),
        }
    }

    fn build_menus(&mut self, cx: &mut Context<Self>) {
        let frame = cx.weak_entity();
        let ctx = &self.ctx;
        let open_url = |url: String| move |_: &mut Window, cx: &mut App| cx.open_url(&url);
        let (proxy, serving) = (self.proxy_server.clone(), self.proxy_server.clone());

        let suite = TopMenu::new(
            "RustSuite",
            vec![
                Entry::item("Search", on_ctx(ctx, open_search)),
                Entry::Separator,
                Entry::item("Settings", |window, cx| settings_dialog::open(Some(window), None, cx)),
                Entry::built(settings_dialog::user_settings_menu),
                Entry::Separator,
                Entry::item("Save state", on_ctx(ctx, project::save_dialog)),
                Entry::item("Restore state", on_ctx(ctx, project::restore_dialog)),
                Entry::Separator,
                Entry::item("Exit", on_ctx(ctx, project::confirm_exit)),
            ],
        );
        let project_menu = TopMenu::new(
            "Project",
            vec![
                Entry::built(settings_dialog::project_settings_menu),
                Entry::item("Rename", on_ctx(ctx, project::rename_project)),
                Entry::item("Save copy", on_ctx(ctx, project::save_project_copy)),
                Entry::item("Import project file", on_ctx(ctx, project::import_dialog)),
                Entry::Separator,
                Entry::item("Project size", on_ctx(ctx, project::project_size_dialog::show)),
            ],
        );
        let mut all = vec![suite, project_menu];
        for t in &self.tools {
            for m in t.menus() {
                all.push(TopMenu::new(&capitalise(&m.title), vec![Entry::Built(m.build)]));
            }
        }

        let mut by_name: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for (i, t) in self.tabs.iter().enumerate() {
            let shown = capitalise(&plain_title(&t.title));
            by_name.entry(shown.to_lowercase()).and_modify(|e| e.1 = i).or_insert((shown, i));
        }
        let mut view = vec![Entry::item("Restore default tab layout", on_frame(&frame, |f, _, cx| f.restore_default_layout(cx))), Entry::Separator];
        view.extend(by_name.into_values().map(|(shown, i)| Entry::item(&shown, on_frame(&frame, move |f, _, cx| f.select_index(i, cx)))));
        view.push(Entry::Separator);
        let scale = self.scale;
        let resize = |to: f64| on_frame(&frame, move |f, window, cx| f.relaunch_scaled(to, window, cx));
        let mut size = vec![
            Entry::keyed("Increase text size", IncreaseTextSize, resize(scale + 0.25)),
            Entry::keyed("Decrease text size", DecreaseTextSize, resize(scale - 0.25)),
            Entry::keyed("Reset text size", ResetTextSize, resize(1.0)),
            Entry::Separator,
        ];
        size.extend([1.0, 1.25, 1.5, 2.0].map(|f: f64| Entry::item(&format!("{}%", (f * 100.0) as i32), resize(f))));
        view.push(Entry::submenu("Text size", size));
        all.push(TopMenu::new("View", view));

        let url = Unbuilt::PROJECT_URL;
        all.push(TopMenu::new(
            "Help",
            vec![
                Entry::item("RustSuite documentation", open_url(format!("{url}#readme"))),
                Entry::item("Getting started", move |window, cx| {
                    let listener = serving().and_then(|s| s.listeners().iter().find(|l| l.running).cloned());
                    help::show_proxy_help(listener.as_ref(), window, cx);
                }),
                Entry::Separator,
                Entry::item("Support Center", open_url(format!("{url}/issues"))),
                Entry::item("Release notes", open_url(format!("{url}/releases"))),
                Entry::item("Report bug", open_url(format!("{url}/issues/new"))),
                Entry::item("Diagnostics", help::show_diagnostics),
                Entry::item("Health check for RustSuite's browser", move |window, cx| {
                    let server = proxy();
                    help::show_browser_health(server.as_ref().is_some_and(|s| s.any_running()), server.is_some(), window, cx);
                }),
                Entry::Separator,
                Entry::item("About", about_dialog::show),
                Entry::item("Check for updates", open_url(format!("{url}/releases/latest"))),
                Entry::item("Clean RustSuite from computer", on_ctx(ctx, help::clean_from_computer)),
            ],
        ));
        self.menus = Rc::new(all);
        cx.notify();
    }

    fn listen(&self, cx: &mut Context<Self>) {
        let heard = bridge::connect(cx, |f: &mut SuiteFrame, batch: Vec<Heard>, cx| {
            for h in batch {
                match h {
                    // It asks first, and says itself that there is something new.
                    Heard::Sent(tool) if tool == MessageActions::FINDINGS => {}
                    Heard::Sent(tool) => f.badge_tool(&tool, cx),
                    Heard::Alert => f.events_tip = Some(format!("{} events", f.ctx.alerts().len()).into()),
                }
            }
            cx.notify();
        });
        let h = heard.clone();
        self.ctx.add_send_listener(Arc::new(move |tool: &str| {
            h.post(Heard::Sent(tool.to_string()));
        }));
        self.ctx.add_alert_listener(Arc::new(move |_: &Arc<Alert>| {
            heard.post(Heard::Alert);
        }));
    }

    /// Takes the context's one project-file listener.
    fn keep_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        client_frame::set_title(window, &self.title, cx);
        let poster = bridge::connect_in(window, cx, |f: &mut Self, _: Vec<()>, window, cx| {
            f.title = project::window_title(&f.ctx).into();
            client_frame::set_title(window, &f.title, cx);
            cx.notify();
        });
        self.ctx.on_project_file(Arc::new(move || {
            poster.post(());
        }));
    }

    fn icon_strip(&self, cx: &mut Context<Self>) -> Div {
        let frame = cx.weak_entity();
        let mut strip = div().flex().flex_none().items_center();
        for action in title_actions(&self.ctx.settings().get(TITLE_ACTIONS, "")) {
            let button = match action {
                "Open browser" => {
                    let (ctx, proxy) = (self.ctx.clone(), self.proxy_server.clone());
                    icon_button("title-browser", tool_icons::browser(), "Open browser", move |window, cx| rustsuite_proxy::browser_setup::launch_browser(&ctx, proxy(), window, cx))
                }
                "Open command palette" => {
                    let (frame, anchor) = (frame.clone(), self.palette_anchor.clone());
                    icon_button("title-palette", tool_icons::console(), &palette_tip(), move |window, cx| {
                        let _ = frame.update(cx, |f, cx| f.open_palette(window, cx));
                    })
                    .child(canvas(move |bounds, _, _| anchor.set(Some(bounds)), |_, _, _, _| {}).absolute().top_0().left_0().size_full())
                }
                _ => {
                    let ctx = self.ctx.clone();
                    icon_button("title-search", tool_icons::search(), "Search", move |window, cx| open_search(&ctx, window, cx))
                }
            };
            strip = strip.child(button.test_support());
        }
        strip.child(icon_button("title-settings", tool_icons::gear(), "Settings", |window, cx| settings_dialog::open(Some(window), None, cx)).test_support())
    }

    fn dock(&self, name: &'static str, cx: &mut Context<Self>) -> Div {
        let frame = cx.weak_entity();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("dock-head")
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_b_1()
                    .border_color(ui::grid())
                    .pt(px(4.))
                    .pb(px(4.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .child(ui::bold(name))
                    .child(
                        div()
                            .id("dock-close")
                            .flex_none()
                            .child(glyphs::button("dock-close-button", glyphs::cross(14.0, palette().icon), "Close", move |_, cx| {
                                let _ = frame.update(cx, |f, cx| f.toggle_bottom(name, cx));
                            }))
                            .test_support(),
                    )
                    .test_support(),
            )
            .child(div().flex_1().min_h_0().w_full().child(self.alerts_panel.clone()))
    }
}

fn on_ctx(ctx: &Arc<SuiteContext>, f: fn(&Arc<SuiteContext>, &mut Window, &mut App)) -> impl Fn(&mut Window, &mut App) + 'static {
    let ctx = ctx.clone();
    move |window, cx| f(&ctx, window, cx)
}

fn on_frame(frame: &WeakEntity<SuiteFrame>, f: impl Fn(&mut SuiteFrame, &mut Window, &mut Context<SuiteFrame>) + 'static) -> impl Fn(&mut Window, &mut App) + 'static {
    let frame = frame.clone();
    move |window, cx| {
        let _ = frame.update(cx, |this, cx| f(this, window, cx));
    }
}

impl Focusable for SuiteFrame {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Whether the merged menus draw the window's title bar: on Linux only where the desktop draws none.
pub fn own_title_bar(merged: bool, decorations: Decorations) -> bool {
    merged && (!cfg!(target_os = "linux") || matches!(decorations, Decorations::Client { .. }))
}

fn palette_tip() -> String {
    format!("Command palette ({}+K)", if Os::MAC { "Cmd" } else { "Ctrl" })
}

fn icon_button(id: &'static str, icon: impl IntoElement, tip: &str, action: impl Fn(&mut Window, &mut App) + 'static) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .pt(px(2.))
        .pb(px(2.))
        .pl(px(5.))
        .pr(px(4.))
        .cursor_pointer()
        .child(icon)
        .map(|d| ui::tooltip(d, ui::tip(tip)))
        .on_click(move |_, window, cx| action(window, cx))
}

fn open_search(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    if let Err(e) = search_window::open(ctx, Some(window), cx) {
        Debug::error(&format!("could not open the search window: {e}"), None);
    }
}

impl Render for SuiteFrame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let viewport = window.viewport_size();
        let own_bar = own_title_bar(self.merged, window.window_decorations());
        // Windows and the Linux client frame draw a border of their own.
        let outline = own_bar && Os::MAC;
        let width = viewport.width.as_f32() - if outline { 2.0 } else { 0.0 };
        let frame = cx.weak_entity();

        if self.reveal {
            self.reveal = false;
            if let Some(sel) = self.selected {
                let widths: Vec<f32> = self.tabs.iter().map(|t| tool_row::tab_width(&t.title, cx)).collect();
                let area = (width - TAB_ROW_RESERVE).max(0.0);
                let room = if widths.iter().sum::<f32>() > area { (area - 2.0 * SCROLL_BUTTON).max(0.0) } else { area };
                self.first_tab = tool_row::first_visible(&widths, room, sel, self.first_tab);
            }
        }
        let (select, scroll) = (frame.clone(), frame.clone());
        let row = ToolRow::new("tools", self.tabs.iter().map(|t| SharedString::from(t.title.clone())).collect(), self.selected, width)
            .first(self.first_tab)
            .on_select(move |i, _, cx| {
                let _ = select.update(cx, |f, cx| f.select_index(i, cx));
            })
            .on_scroll(move |first, _, cx| {
                let _ = scroll.update(cx, |f, cx| {
                    f.first_tab = first;
                    cx.notify();
                });
            })
            .strip(self.icon_strip(cx));
        let page = self.selected.and_then(|i| self.tabs.get(i)).map(|t| t.page.view());
        let top = div().size_full().flex().flex_col().child(row).child(div().flex_1().min_h_0().w_full().children(page));

        let head_h = if own_bar { title_bar::HEIGHT } else { ui::font_height() + 9.0 };
        let status_h = ui::tall(if own_bar { 39.0 } else { 40.0 });
        let middle = match self.bottom {
            None => top.into_any_element(),
            Some(name) => {
                // The dock is about 320 high, with at least 200 above it.
                let centre = viewport.height.as_f32() - head_h - status_h;
                let dock_h = (centre - 200.0).clamp(0.0, 320.0);
                v_resizable(("centre-split", self.dock_opened))
                    .child(resizable_panel().child(top))
                    .child(resizable_panel().size(px(dock_h)).flex_none().child(self.dock(name, cx)))
                    .into_any_element()
            }
        };

        let head = if own_bar {
            let ctx = self.ctx.clone();
            TitleBar {
                title: self.title.clone(),
                menus: menus::bar(&self.menus, true, &self.first_menu).into_any_element(),
                menus_width: menus::bar_width(&self.menus, cx),
                width,
                on_close: Rc::new(move |window: &mut Window, cx: &mut App| project::confirm_exit(&ctx, window, cx)),
            }
            .into_any_element()
        } else {
            div().w_full().flex_none().bg(p.chrome).border_b_1().border_color(p.border).child(menus::bar(&self.menus, false, &self.first_menu)).into_any_element()
        };

        let events = frame.clone();
        let status = StatusBar {
            merged: own_bar,
            status: self.status.clone(),
            events_tip: self.events_tip.clone(),
            on_event_log: Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = events.update(cx, |f, cx| f.toggle_bottom(EVENT_LOG, cx));
            }),
        };

        let palette_layer = self.palette.as_ref().map(|(view, _)| {
            let fallback = Bounds::new(point(px(width - 11.0), px(head_h)), size(px(0.), px(rustsuite_ui::theme::flat_tabbed_pane::tab_height())));
            let at = command_palette::position(self.palette_anchor.get().unwrap_or(fallback), viewport, command_palette::height());
            div().absolute().left(at.x).top(at.y).child(view.clone())
        });

        div()
            .id("suite-frame")
            .key_context(FRAME_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|f, _: &OpenCommandPalette, window, cx| f.open_palette(window, cx)))
            .on_action(cx.listener(|f, _: &IncreaseTextSize, window, cx| f.relaunch_scaled(f.scale + 0.25, window, cx)))
            .on_action(cx.listener(|f, _: &DecreaseTextSize, window, cx| f.relaunch_scaled(f.scale - 0.25, window, cx)))
            .on_action(cx.listener(|f, _: &ResetTextSize, window, cx| f.relaunch_scaled(1.0, window, cx)))
            .on_action(cx.listener(|f, _: &OpenMenu, window, cx| menus::open_first(&f.first_menu, window, cx)))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.bg)
            .when(outline, |d| d.border_1().border_color(hex(OUTLINE)))
            .child(head)
            .child(div().flex_1().min_h_0().w_full().child(middle))
            .child(status)
            .children(palette_layer)
    }
}

struct FrameShell {
    window: AnyWindowHandle,
    frame: WeakEntity<SuiteFrame>,
    shown: Rc<RefCell<String>>,
}

impl Shell for FrameShell {
    fn main_window(&self) -> AnyWindowHandle {
        self.window
    }

    fn select_tool(&self, name: &str, cx: &mut App) {
        let _ = self.frame.update(cx, |f, cx| f.select_tool(name, cx));
    }

    fn selected_tool(&self, _: &App) -> String {
        self.shown.borrow().clone()
    }

    fn select_tab(&self, tool: &str, tab: &str, cx: &mut App) {
        let _ = self.frame.update(cx, |f, cx| f.select_tab(tool, tab, cx));
    }

    fn badge_tool(&self, name: &str, cx: &mut App) {
        let _ = self.frame.update(cx, |f, cx| f.badge_tool(name, cx));
    }

    fn launch_browser(&self, cx: &mut App) {
        let Some((ctx, proxy)) = self.frame.read_with(cx, |f, _| (f.ctx.clone(), f.proxy_server.clone())).ok() else { return };
        let _ = self.window.update(cx, move |_, window, cx| rustsuite_proxy::browser_setup::launch_browser(&ctx, proxy(), window, cx));
    }
}

pub fn install_shell(frame: &Entity<SuiteFrame>, window: AnyWindowHandle, cx: &mut App) {
    let shown = frame.update(cx, |f, _| {
        f.main_window = Some(window);
        f.shown.clone()
    });
    shell::install(Rc::new(FrameShell { window, frame: frame.downgrade(), shown }), cx);
}

fn prepare(ctx: &Arc<SuiteContext>) {
    ctx.ws_store().set_cap_bytes(ProjectOptions::ws_memory_bytes(ctx.settings()));
    install_prompter();
    let timeouts = |s: &Settings| HttpClient::set_default_timeouts(s.get_int("timeout.connect", 120), s.get_int("timeout.read", 120));
    timeouts(ctx.settings());
    let weak = Arc::downgrade(ctx);
    ctx.settings().add_listener(Arc::new(move |key: &str| {
        let Some(ctx) = weak.upgrade() else { return };
        if key.starts_with("timeout.") {
            timeouts(ctx.settings());
        }
        if key == ProjectOptions::WS_MEMORY_MB {
            ctx.ws_store().set_cap_bytes(ProjectOptions::ws_memory_bytes(ctx.settings()));
        }
    }));
    let weak = Arc::downgrade(ctx);
    ctx.add_scope_listener(Arc::new(move || {
        if let Some(ctx) = weak.upgrade() {
            ctx.save_drop_scope();
        }
    }));
}

/// The network thread that met the failure waits while the main window asks. Asked on the UI thread
/// there is no answer: it must not wait on its own dialog.
fn install_prompter() {
    let ui_thread = std::thread::current().id();
    PlatformAuth::set_prompter(Some(Arc::new(move |host: &str, schemes: &str| -> Option<PlatformLogin> {
        if std::thread::current().id() == ui_thread {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        let text = format!("{host} requires credentials ({schemes}).");
        let asked = bridge::invoke_later(move |cx| shell::with_main_window(cx, move |window, cx| ask_login(text, tx, window, cx)));
        if !asked {
            return None;
        }
        rx.recv().ok().flatten()
    })));
}

/// OK with a user name answers with the login; anything else with none.
pub fn ask_login(text: String, answer: mpsc::Sender<Option<PlatformLogin>>, window: &mut Window, cx: &mut App) {
    let user = cx.new(|cx| ui::field_state("", window, cx));
    let password = cx.new(|cx| ui::password_state("", window, cx));
    let domain = cx.new(|cx| ui::field_state("", window, cx));
    let fields = (user.clone(), password.clone(), domain.clone());
    OptionDialog::new("Platform authentication").buttons(&["Cancel", "OK"]).default_button(1).show(
        window,
        cx,
        move |_, cx| {
            let p = palette();
            div()
                .id("platform-auth")
                .p(px(10.))
                .flex()
                .flex_col()
                .child(div().text_color(p.text).child(ui::text(text.clone())))
                .child(div().h(px(8.)))
                .child(ui::form(
                    vec![
                        FormRow::new("Username:", ui::field(&fields.0).id("auth-user")),
                        FormRow::new("Password:", ui::field(&fields.1).id("auth-password")),
                        FormRow::new("Domain (NTLM only):", ui::field(&fields.2).id("auth-domain")),
                    ],
                    cx,
                ))
                .into_any_element()
        },
        move |choice, _, cx| {
            let typed = user.read(cx).value().to_string();
            let login =
                (choice == Some(1) && !typed.trim().is_empty()).then(|| PlatformLogin::new("", typed.trim(), &password.read(cx).value(), domain.read(cx).value().trim(), ""));
            let _ = answer.send(login);
        },
    );
}

fn window_options(title: &str, merged: bool, cx: &mut App) -> WindowOptions {
    let display = cx.primary_display();
    let work = display.as_ref().map(|d| d.visible_bounds());
    let (w, h, maximise) = match work {
        Some(b) => Main::window_size(b.size.width.as_f32() as i32, b.size.height.as_f32() as i32),
        None => (1280, 860, false),
    };
    let display_id = display.map(|d| d.id());
    let bounds = Bounds::centered(display_id, size(px(w as f32), px(h as f32)), cx);
    WindowOptions {
        window_bounds: Some(if maximise { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        titlebar: Some(TitlebarOptions { title: Some(title.to_string().into()), appears_transparent: merged, traffic_light_position: None }),
        // Linux asks the desktop for its decorations; where it has none (GNOME on Wayland), the
        // merged menus draw the title bar.
        window_decorations: Some(if merged && !cfg!(target_os = "linux") { WindowDecorations::Client } else { WindowDecorations::Server }),
        app_owns_titlebar_drag: merged,
        window_min_size: Some(size(px(640.), px(400.))),
        display_id,
        icon: app_icon::window_icon(),
        app_id: Some(windows::APP_ID.into()),
        ..Default::default()
    }
}

/// Open the main window over `tools`, in tab order, and make it the shell.
pub fn open(ctx: &Arc<SuiteContext>, tools: Vec<Box<dyn ToolUi>>, proxy_server: ProxyServerFn, cx: &mut App) -> Result<(AnyWindowHandle, Entity<SuiteFrame>)> {
    prepare(ctx);
    let merged = windows::merged(ctx.settings());
    let window_options = window_options(&project::window_title(ctx), merged, cx);
    let built = ctx.clone();
    let (handle, frame) = gpui_kit::open_window(window_options, cx, move |window, cx| {
        #[cfg(target_os = "macos")]
        if merged {
            window.set_native_titlebar_visibility(false);
        }
        cx.new(|cx| SuiteFrame::new(&built, tools, proxy_server, window, cx))
    })?;
    install_shell(&frame, handle, cx);

    let sink = frame.downgrade();
    project::set_status_sink(
        move |s, cx| {
            let _ = sink.update(cx, |f, cx| {
                f.status = s;
                cx.notify();
            });
        },
        cx,
    );
    project::start_autosave(ctx, cx);

    hotkeys::bind_keys(cx);
    command_palette::bind_keys(cx);
    hotkeys::install(frame.downgrade(), cx);
    let quit = ctx.clone();
    hotkeys::install_app_menu(move |window, cx| project::confirm_exit(&quit, window, cx), cx);

    let closing = ctx.clone();
    handle.update(cx, |_, window, cx| {
        client_frame::on_close(window, cx, move |window, cx| {
            project::confirm_exit(&closing, window, cx);
            false
        });
        if cfg!(target_os = "linux") && !merged {
            client_frame::show_bar(window, cx);
        }
        frame.update(cx, |f, cx| {
            f.keep_title(window, cx);
            window.focus(&f.focus, cx);
        });
    })?;
    Ok((handle, frame))
}

#[cfg(test)]
mod tests {
    use super::own_title_bar;
    use gpui_kit::{Decorations, Tiling};

    #[test]
    fn the_merged_bar_is_drawn_where_no_desktop_draws_one() {
        let client = Decorations::Client { tiling: Tiling::default() };
        assert!(!own_title_bar(false, client) && !own_title_bar(false, Decorations::Server));
        assert!(own_title_bar(true, client));
        assert_eq!(own_title_bar(true, Decorations::Server), !cfg!(target_os = "linux"), "Linux: the menu strip under the desktop's own bar");
    }
}
