//! The main menus as one model, which draws the menu bar and is searched by hotkeys.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::base::actions::Confirm;
use gpui_kit::component::Selectable;
use gpui_kit::component::menu::{DropdownMenu, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::ui::HotkeyMenuItem;
use rustsuite_ui::theme::palette;
use rustsuite_ui::tool::MenuBuilder;
use rustsuite_ui::ui::{self, UiFont as _};

pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

pub enum Entry {
    /// `action` only shows its key at the right of the row; `run` is what choosing it does.
    Item {
        label: SharedString,
        action: Option<Box<dyn Action>>,
        run: Run,
    },
    Separator,
    Submenu {
        label: SharedString,
        entries: Rc<Vec<Entry>>,
    },
    /// Rows another module builds into the menu. Hotkeys cannot see into them.
    Built(MenuBuilder),
}

impl Entry {
    pub fn item(label: &str, run: impl Fn(&mut Window, &mut App) + 'static) -> Entry {
        Entry::Item { label: ui::sentence(label).into(), action: None, run: Rc::new(run) }
    }

    pub fn keyed(label: &str, action: impl Action, run: impl Fn(&mut Window, &mut App) + 'static) -> Entry {
        Entry::Item { label: ui::sentence(label).into(), action: Some(Box::new(action)), run: Rc::new(run) }
    }

    pub fn submenu(label: &str, entries: Vec<Entry>) -> Entry {
        Entry::Submenu { label: label.to_string().into(), entries: Rc::new(entries) }
    }

    pub fn built(build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Entry {
        Entry::Built(Rc::new(build))
    }

    /// "-" for a separator, "*" for built rows.
    pub fn label(&self) -> &str {
        match self {
            Entry::Item { label, .. } | Entry::Submenu { label, .. } => label,
            Entry::Separator => "-",
            Entry::Built(_) => "*",
        }
    }
}

pub struct TopMenu {
    pub title: SharedString,
    pub entries: Rc<Vec<Entry>>,
}

impl TopMenu {
    pub fn new(title: &str, entries: Vec<Entry>) -> TopMenu {
        TopMenu { title: title.to_string().into(), entries: Rc::new(entries) }
    }

    /// A submenu's rows follow it, indented by two spaces.
    pub fn outline(&self) -> Vec<String> {
        fn walk(entries: &[Entry], depth: usize, out: &mut Vec<String>) {
            for e in entries {
                out.push(format!("{}{}", "  ".repeat(depth), e.label()));
                if let Entry::Submenu { entries, .. } = e {
                    walk(entries, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.entries, 0, &mut out);
        out
    }
}

pub fn fill(mut menu: PopupMenu, entries: &[Entry], window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    for entry in entries {
        menu = match entry {
            Entry::Item { label, action, run } => {
                let run = run.clone();
                let item = PopupMenuItem::new(label.clone()).on_click(move |_, window, cx| run(window, cx));
                menu.item(match action {
                    Some(a) => item.action(a.boxed_clone()),
                    None => item,
                })
            }
            Entry::Separator => menu.separator(),
            Entry::Submenu { label, entries } => {
                let entries = entries.clone();
                menu.submenu(label.clone(), window, cx, move |m, window, cx| fill(m, &entries, window, cx))
            }
            Entry::Built(build) => build(menu, window, cx),
        };
    }
    menu
}

/// Choosing an item queues what it runs in `chosen`: the dispatcher has no window to give it.
pub fn hotkey_items(menus: &[TopMenu], chosen: &Rc<RefCell<Vec<Run>>>) -> Vec<HotkeyMenuItem> {
    menus.iter().map(|m| HotkeyMenuItem::menu(&m.title, items(&m.entries, chosen))).collect()
}

fn items(entries: &[Entry], chosen: &Rc<RefCell<Vec<Run>>>) -> Vec<HotkeyMenuItem> {
    entries
        .iter()
        .filter_map(|e| match e {
            Entry::Item { label, run, .. } => {
                let (run, chosen) = (run.clone(), chosen.clone());
                Some(HotkeyMenuItem::item(label, move || chosen.borrow_mut().push(run.clone())))
            }
            Entry::Submenu { label, entries } => Some(HotkeyMenuItem::menu(label, items(entries, chosen))),
            Entry::Separator | Entry::Built(_) => None,
        })
        .collect()
}

#[derive(IntoElement)]
pub struct MenuTitle {
    base: Stateful<Div>,
    open: bool,
}

impl MenuTitle {
    pub fn new(id: impl Into<ElementId>, title: SharedString, in_title_bar: bool) -> Self {
        let pad = if in_title_bar { 9.0 } else { 4.0 };
        let base = div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .px(px(8.))
            .py(px(pad))
            .plain_font()
            .line_height(px(ui::font_height()))
            .text_color(palette().text)
            .whitespace_nowrap()
            .child(ui::text(title));
        MenuTitle { base, open: false }
    }
}

impl Styled for MenuTitle {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for MenuTitle {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for MenuTitle {}

impl Selectable for MenuTitle {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl DropdownMenu for MenuTitle {}

impl RenderOnce for MenuTitle {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.base.when(self.open, |d| d.bg(palette().accent_light)).test_support()
    }
}

/// `first` reaches the first menu without taking the focus: [`open_first`] opens it.
pub fn bar(menus: &[TopMenu], in_title_bar: bool, first: &FocusHandle) -> Div {
    div().flex().flex_none().items_center().children(menus.iter().enumerate().map(move |(i, m)| {
        let entries = m.entries.clone();
        let mut title = MenuTitle::new(("menu", i), m.title.clone(), in_title_bar);
        if i == 0 {
            let first = first.clone();
            title.base = title.base.child(canvas(move |_, window, cx| window.set_focus_handle(&first, cx), |_, _, _, _| {}).absolute());
        }
        title.dropdown_menu(move |menu, window, cx| fill(menu, &entries, window, cx))
    }))
}

/// Opens, or closes, the menu `first` reaches in [`bar`].
pub fn open_first(first: &FocusHandle, window: &mut Window, cx: &mut App) {
    let first = first.clone();
    window.defer(cx, move |window, cx| first.dispatch_action(&Confirm { secondary: false }, window, cx));
}

pub fn bar_width(menus: &[TopMenu], cx: &App) -> f32 {
    menus.iter().map(|m| ui::text_width(&m.title, ui::font_size(), false, cx) + 16.0).sum()
}
