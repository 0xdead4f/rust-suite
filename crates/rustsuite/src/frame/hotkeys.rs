//! The hotkey dispatcher, the main window's fixed keys and the macOS application menu. The
//! dispatcher sees a key only once nothing else took it, so the focused field's keys and the fixed
//! keys come first.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::*;
use rustsuite_core::core::Os;
use rustsuite_core::ui::{HotkeyFocus, HotkeyFrame, HotkeyMenuItem, Hotkeys};
use rustsuite_ui::message_editor::kit_action;
use rustsuite_ui::{about_dialog, settings_dialog, shell, ui};

use super::menus::{self, Run, TopMenu};
use super::suite_frame::SuiteFrame;
use super::tool_row::capitalise;

actions!(rustsuite, [OpenCommandPalette, IncreaseTextSize, DecreaseTextSize, ResetTextSize, OpenMenu, About, OpenSettings, Quit]);

pub const FRAME_CONTEXT: &str = "SuiteFrame";

/// gpui-component's text input.
const INPUT: &str = "Input";

pub fn bind_keys(cx: &mut App) {
    let at = Some(FRAME_CONTEXT);
    // Off macOS Ctrl+= and Ctrl+- are the default hotkeys of the next and the previous tab.
    let [k, more, less, reset] = if Os::MAC { ["cmd-k", "cmd-=", "cmd--", "cmd-0"] } else { ["ctrl-k", "ctrl-+", "ctrl-_", "ctrl-0"] };
    cx.bind_keys([
        KeyBinding::new(k, OpenCommandPalette, at),
        KeyBinding::new(more, IncreaseTextSize, at),
        KeyBinding::new(less, DecreaseTextSize, at),
        KeyBinding::new(reset, ResetTextSize, at),
        KeyBinding::new("f10", OpenMenu, at),
    ]);
    if Os::MAC {
        cx.bind_keys([KeyBinding::new("cmd-,", OpenSettings, None), KeyBinding::new("cmd-q", Quit, None)]);
    }
}

/// Quit goes through `quit`, the main window's confirm, never straight out.
pub fn install_app_menu(quit: impl Fn(&mut Window, &mut App) + 'static, cx: &mut App) {
    let quit = Rc::new(quit);
    cx.on_action(|_: &About, cx| shell::with_main_window(cx, about_dialog::show));
    cx.on_action(|_: &OpenSettings, cx| settings_dialog::open(None, None, cx));
    cx.on_action(move |_: &Quit, cx| {
        let quit = quit.clone();
        shell::with_main_window(cx, move |window, cx| quit(window, cx));
    });
    if Os::MAC {
        cx.set_menus([Menu {
            name: "RustSuite".into(),
            items: vec![
                MenuItem::action("About RustSuite", About),
                MenuItem::separator(),
                MenuItem::action("Settings...", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Quit RustSuite", Quit),
            ],
            disabled: false,
        }]);
    }
}

/// None for the `rustsuite-*` actions: only the message editor has them, and it carries them out
/// itself.
pub fn editor_action(kit: &str) -> Option<Box<dyn Action>> {
    kit_action(kit).filter(|_| !kit.starts_with("rustsuite-"))
}

/// Run once the dispatcher is done, in the window the key was pressed in or in the main window.
type Job = Box<dyn FnOnce(&mut Window, &mut App)>;

struct Focus {
    input: bool,
    in_main: bool,
    here: Rc<RefCell<Vec<Job>>>,
}

impl HotkeyFocus for Focus {
    fn run_editor_action(&self, kit: &str) -> bool {
        let Some(action) = editor_action(kit).filter(|_| self.input) else { return false };
        self.here.borrow_mut().push(Box::new(move |window, cx| window.dispatch_action(action, cx)));
        true
    }

    fn in_main_frame(&self) -> bool {
        self.in_main
    }
}

struct Frame {
    menus: Rc<Vec<TopMenu>>,
    tools: Vec<(String, Vec<String>)>,
    frame: WeakEntity<SuiteFrame>,
    chosen: Rc<RefCell<Vec<Run>>>,
    main: Rc<RefCell<Vec<Job>>>,
}

impl HotkeyFrame for Frame {
    fn menu_bar(&self) -> Option<Vec<HotkeyMenuItem>> {
        Some(menus::hotkey_items(&self.menus, &self.chosen))
    }

    fn select_tool(&self, tool: &str, sub: Option<&str>) -> bool {
        let Some(i) = self.tools.iter().position(|(name, _)| capitalise(name).eq_ignore_ascii_case(tool)) else { return false };
        let inner = sub.and_then(|s| self.tools[i].1.iter().position(|t| t.eq_ignore_ascii_case(s)));
        let frame = self.frame.clone();
        self.main.borrow_mut().push(Box::new(move |_, cx| {
            let _ = frame.update(cx, |f, cx| f.go_to(i, inner, cx));
        }));
        true
    }

    fn to_front(&self) {
        self.main.borrow_mut().push(Box::new(|window, _| window.activate_window()));
    }

    fn open_settings(&self) {
        self.main.borrow_mut().push(Box::new(|window, cx| settings_dialog::open(Some(window), None, cx)));
    }
}

pub fn install(frame: WeakEntity<SuiteFrame>, cx: &mut App) {
    cx.observe_keystrokes(move |e, window, cx| {
        if e.action.is_some() {
            return;
        }
        let Some(pressed) = ui::key_press(&e.keystroke).and_then(|p| Hotkeys::text(&p)) else { return };
        let Some(entity) = frame.upgrade() else { return };
        let (settings, menus, tools, main) = {
            let f = entity.read(cx);
            (f.context().settings().clone(), f.menus(), f.tool_titles(cx), f.main_window())
        };
        let Some(action) = Hotkeys::bound(Some(&settings), &pressed) else { return };
        let (here, main_jobs, chosen) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let focus = Focus { input: e.context_stack.iter().any(|c| c.contains(INPUT)), in_main: main == Some(window.window_handle()), here: here.clone() };
        let adapter = Frame { menus, tools, frame: frame.clone(), chosen: chosen.clone(), main: main_jobs.clone() };
        if !Hotkeys::perform(action, Some(&focus), Some(&adapter)) {
            if focus.in_main && entity.update(cx, |f, cx| f.hotkey(action.name, window, cx)) {
                cx.stop_propagation();
            }
            return;
        }
        cx.stop_propagation();
        for job in here.take() {
            job(window, cx);
        }
        let main_jobs: Vec<Job> = main_jobs.take();
        let chosen: Vec<Run> = chosen.take();
        if !main_jobs.is_empty() || !chosen.is_empty() {
            shell::with_main_window(cx, move |window, cx| {
                for run in chosen {
                    run(window, cx);
                }
                for job in main_jobs {
                    job(window, cx);
                }
            });
        }
    })
    .detach();
}
