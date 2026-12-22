//! The shared widgets: the strip beside a panel, tooltips, and the keyboard.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::test_support::{snapshots, texts};
use gpui_kit::base::{GlobalState, TestSupportExt as _};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenuItem};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Context, ElementId, Entity, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels, Render, StatefulInteractiveElement, Styled,
    TestAppContext, Window, black, div, px, size,
};
use rustsuite_core::ui::MessageEditorModel;
use rustsuite_ui::glyphs;
use rustsuite_ui::message_editor::MessageEditor;
use rustsuite_ui::row_tree::{RowTree, TreeNode};
use rustsuite_ui::side_dock::{self, DockState, Item};
use rustsuite_ui::small_switch::small_switch;
use rustsuite_ui::testing;
use rustsuite_ui::ui;
use rustsuite_ui::vertical_tab::vertical_tab;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct Dock(Entity<DockState>, Entity<Blank>);

impl Render for Dock {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let items = ["Payloads", "Resource pool", "Settings"].map(|n| Item::new(n, self.1.clone(), None)).into();
        // A short pane above another, as over the open event log.
        div().size_full().child(div().h(HEIGHT).child(side_dock::build(&self.0, div(), items, false, true, "Settings", |_, _| {})))
    }
}

const HEIGHT: Pixels = px(200.);

fn in_window<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
    cx.run_until_parked();
    let r = cx
        .update_window(window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("the window is open");
    cx.run_until_parked();
    r
}

#[gpui_kit::test]
fn the_gear_stays_inside_a_short_strip(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(900.), px(600.)), |_, cx| {
        let (state, pane) = (DockState::new(cx), cx.new(|_| Blank));
        cx.new(|_| Dock(state, pane))
    });
    let gear = in_window(cx, window, |window, _| {
        let is_gear = |id: Option<&ElementId>| matches!(id, Some(ElementId::NamedChild(_, name)) if name == "gear");
        snapshots(window).iter().find(|s| is_gear(s.path().last())).expect("the gear").bounds()
    });
    assert!(gear.bottom() <= HEIGHT, "{gear:?}");
}

struct ShortEditor(Entity<MessageEditor>);

impl Render for ShortEditor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(div().h(HEIGHT).child(self.0.clone()))
    }
}

#[gpui_kit::test]
fn the_editors_gear_stays_inside_a_short_strip(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(900.), px(600.)), |window, cx| {
        let editor = cx.new(|cx| MessageEditor::new(None, MessageEditorModel::RESPONSE, false, window, cx));
        cx.new(|_| ShortEditor(editor))
    });
    let gear = in_window(cx, window, |window, _| window.find("dock-gear").bounds());
    assert!(gear.bottom() <= HEIGHT, "{gear:?}");
}

struct Tipped;

impl Render for Tipped {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let add = ui::button_tip("tipped", "Add", "Add an item").on_click(|_, window, cx| ui::message_dialog(window, cx, ui::DialogKind::Info, "Add", "An item was added."));
        div().size_full().flex().justify_between().child(add).child(ui::button("other", "Other"))
    }
}

#[gpui_kit::test]
fn a_click_keeps_the_buttons_tooltip_away(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(600.), px(300.)), |_, cx| cx.new(|_| Tipped));
    let shows = |cx: &mut TestAppContext| {
        cx.executor().advance_clock(Duration::from_millis(600));
        in_window(cx, window, |window, _| texts(window).iter().any(|t| t.text() == "Add an item"))
    };
    in_window(cx, window, |window, cx| window.hover("tipped", cx));
    assert!(shows(cx), "after a rest on the button");
    in_window(cx, window, |window, cx| window.hover("other", cx));
    assert!(!shows(cx));
    in_window(cx, window, |window, cx| window.click("tipped", cx));
    assert!(!shows(cx), "not over the dialog the click opened");
    press(cx, window, "escape");
    in_window(cx, window, |window, cx| window.hover("other", cx));
    in_window(cx, window, |window, cx| window.hover("tipped", cx));
    assert!(shows(cx), "on coming back");
}

/// A gear with a menu, a chooser, and a box of rows with a context menu, each with a tooltip.
struct Menus(Entity<ui::ComboState>);

impl Render for Menus {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let gear = glyphs::IconButton::new("gear", glyphs::gear(20., black())).tip("Settings for this section");
        let rows = (0..8usize).map(|i| div().id(("row", i)).h(px(20.)).test_support().child(format!("Row {i}")));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(40.))
            .child(
                div()
                    .flex()
                    .gap(px(100.))
                    .child(gear.dropdown_menu(|m, _, _| m.item(PopupMenuItem::new("Restore defaults"))))
                    .child(ui::tooltip(div().id("kind").w(px(200.)), "Choose the kind").test_support().child(ui::combo(&self.0)))
                    .child(ui::button("other", "Other")),
            )
            .child(
                ui::tooltip(div().id("rows").w(px(400.)).h(px(200.)), "The row failed")
                    .test_support()
                    .children(rows)
                    .context_menu(|m, _, _| m.item(PopupMenuItem::new("Copy row"))),
            )
    }
}

fn menus(cx: &mut TestAppContext) -> AnyWindowHandle {
    testing::open(cx, size(px(900.), px(500.)), |window, cx| {
        let kind = cx.new(|cx| ui::combo_state(["First", "Second"], Some(0), window, cx));
        cx.new(|_| Menus(kind))
    })
    .0
}

fn tip_shows(cx: &mut TestAppContext, window: AnyWindowHandle, tip: &str) -> bool {
    cx.executor().advance_clock(Duration::from_millis(600));
    in_window(cx, window, |window, _| texts(window).iter().any(|t| t.text() == tip))
}

/// A menu, or a chooser's list.
fn popup_open(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
    in_window(cx, window, |window, cx| window.try_find("popup-menu").is_some() || GlobalState::is_in_deferred_context(cx))
}

fn move_to(cx: &mut TestAppContext, window: AnyWindowHandle, at: gpui_kit::Point<Pixels>) {
    in_window(cx, window, |window, cx| window.simulate_mouse_move(at, cx));
}

#[gpui_kit::test]
fn a_tooltip_stays_away_while_the_menu_or_list_its_control_opened_is_open(cx: &mut TestAppContext) {
    let window = menus(cx);
    for (id, tip) in [("gear", "Settings for this section"), ("kind", "Choose the kind")] {
        let control = in_window(cx, window, |window, _| window.find(id).bounds());
        let inside = |dx: f32| control.center() + gpui_kit::point(px(dx), px(2.));
        // Pressed at once, and pressed after the tooltip came up.
        for rest in [false, true] {
            in_window(cx, window, |window, cx| window.hover(id, cx));
            if rest {
                assert!(tip_shows(cx, window, tip), "{id}: a rest on it");
            }
            in_window(cx, window, |window, cx| window.click(id, cx));
            assert!(popup_open(cx, window), "{id} opens");
            move_to(cx, window, inside(5.));
            assert!(!tip_shows(cx, window, tip), "{id}: a move inside it while open, rest {rest}");
            // Into the menu or list below it, and back.
            move_to(cx, window, control.bottom_left() + gpui_kit::point(px(10.), px(14.)));
            move_to(cx, window, inside(-5.));
            assert!(!tip_shows(cx, window, tip), "{id}: back from what it opened, rest {rest}");
            press(cx, window, "escape");
            assert!(!popup_open(cx, window), "{id} closes");
            in_window(cx, window, |window, cx| window.hover("other", cx));
            in_window(cx, window, |window, cx| window.hover(id, cx));
            assert!(tip_shows(cx, window, tip), "{id}: once closed, rest {rest}");
            in_window(cx, window, |window, cx| window.hover("other", cx));
        }
    }
    let rows = in_window(cx, window, |window, _| window.find("rows").bounds());
    in_window(cx, window, |window, cx| window.right_click("rows", cx));
    assert!(popup_open(cx, window), "the context menu opens");
    move_to(cx, window, rows.origin + gpui_kit::point(px(10.), px(10.)));
    assert!(!tip_shows(cx, window, "The row failed"), "not over the context menu");
}

#[gpui_kit::test]
fn a_click_on_a_row_keeps_the_tooltip_of_the_box_around_it(cx: &mut TestAppContext) {
    let window = menus(cx);
    let rows = in_window(cx, window, |window, _| window.find("rows").bounds());
    for row in [1usize, 3] {
        in_window(cx, window, |window, cx| window.click(("row", row), cx));
        move_to(cx, window, rows.origin + gpui_kit::point(px(30. + row as f32 * 20.), px(150.)));
        assert!(tip_shows(cx, window, "The row failed"), "after a click on row {row}");
    }
}

/// A bar over the whole window that opens a dialog with a help button, which opens another.
struct Filter;

impl Render for Filter {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        ui::tooltip(div().id("bar").size_full(), "Change the filter").test_support().on_click(|_, window, cx| {
            window.open_dialog(cx, |dialog, _, _| {
                let help = glyphs::IconButton::new("help", glyphs::help(22., black())).tip("Help for the filter");
                dialog.child(help.on_click(|_, window, cx| ui::message_dialog(window, cx, ui::DialogKind::Info, "Filter", "How the filter works.")))
            })
        })
    }
}

#[gpui_kit::test]
fn a_control_in_the_dialog_a_press_opened_keeps_its_tooltip(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(900.), px(500.)), |_, cx| cx.new(|_| Filter));
    in_window(cx, window, |window, cx| window.click("bar", cx));
    in_window(cx, window, |window, cx| window.hover("help", cx));
    assert!(tip_shows(cx, window, "Help for the filter"), "over the bar the dialog came from");
}

#[gpui_kit::test]
fn a_tooltip_stays_away_while_the_nested_dialog_its_control_opened_is_open(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(900.), px(500.)), |_, cx| cx.new(|_| Filter));
    in_window(cx, window, |window, cx| window.click("bar", cx));
    // Pressed before the tooltip came up.
    in_window(cx, window, |window, cx| window.hover("help", cx));
    in_window(cx, window, |window, cx| window.click("help", cx));
    assert!(in_window(cx, window, |window, _| texts(window).iter().any(|t| t.text() == "How the filter works.")), "the nested dialog opens");
    assert!(!tip_shows(cx, window, "Help for the filter"), "not over the nested dialog");
    press(cx, window, "escape");
    in_window(cx, window, |window, cx| window.hover("help", cx));
    assert!(tip_shows(cx, window, "Help for the filter"), "once it closed");
}

fn press(cx: &mut TestAppContext, window: AnyWindowHandle, key: &str) {
    in_window(cx, window, |window, cx| window.press(key, cx));
}

/// A field before one of each control, with what was done to them, in a pane that takes the focus
/// as the tools do.
struct Controls {
    pane: FocusHandle,
    field: Entity<InputState>,
    done: Rc<RefCell<Vec<&'static str>>>,
}

impl Render for Controls {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let does = |what| {
            let done = self.done.clone();
            move || done.borrow_mut().push(what)
        };
        let (button, off, icon, check, radio, switch, segment) = (does("button"), does("disabled"), does("icon"), does("check"), does("radio"), does("switch"), does("segment"));
        div()
            .track_focus(&self.pane)
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .child(ui::field(&self.field))
            .child(ui::button("button", "Send").on_click(move |_, _, _| button()))
            .child(ui::button("off", "Cancel").disabled(true).on_click(move |_, _, _| off()))
            .child(glyphs::button("icon", glyphs::gear(16., black()), "Settings", move |_, _| icon()))
            .child(ui::check("check", "Tick", false).on_change(move |_, _, _| check()))
            .child(ui::radio("radio", "Radio", false).on_change(move |_, _, _| radio()))
            .child(small_switch("switch", false).on_toggle(move |_, _, _| switch()))
            .child(ui::segmented("segments", &["One"], 1, move |_, _, _| segment()))
    }
}

fn controls(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<Controls>) {
    testing::open(cx, size(px(600.), px(400.)), |window, cx| {
        let field = cx.new(|cx| ui::field_state("", window, cx));
        field.update(cx, |f, cx| f.focus(window, cx));
        cx.new(|cx| Controls { pane: cx.focus_handle(), field, done: Rc::default() })
    })
}

#[gpui_kit::test]
fn tab_reaches_every_control_and_space_and_enter_work_it(cx: &mut TestAppContext) {
    let (window, view) = controls(cx);
    in_window(cx, window, |window, cx| window.press("tab", cx));
    // Every control, as the rig's `ids` asks it.
    let focused: Vec<_> = in_window(cx, window, |window, _| snapshots(window).iter().filter(|s| s.focused() == Some(true)).map(|s| s.path().last().cloned()).collect());
    assert_eq!(focused, [Some(ElementId::from("button"))]);
    in_window(cx, window, |window, cx| window.press("shift-tab", cx));
    for key in ["space", "enter"] {
        view.update(cx, |v, _| v.done.borrow_mut().clear());
        for _ in 0..6 {
            in_window(cx, window, |window, cx| window.press("tab", cx));
            in_window(cx, window, |window, cx| window.press(key, cx));
        }
        in_window(cx, window, |window, cx| window.press("tab", cx));
        assert_eq!(*view.read_with(cx, |v, _| v.done.clone()).borrow(), ["button", "icon", "check", "radio", "switch", "segment"], "{key}");
    }
}

#[gpui_kit::test]
fn a_click_on_a_button_leaves_the_typing_where_it_is(cx: &mut TestAppContext) {
    let (window, view) = controls(cx);
    for control in ["button", "icon", "check"] {
        in_window(cx, window, |window, cx| window.click(control, cx));
    }
    in_window(cx, window, |window, cx| window.input("more", cx));
    assert_eq!(view.read_with(cx, |v, cx| v.field.read(cx).value()), "more");
    assert_eq!(*view.read_with(cx, |v, _| v.done.clone()).borrow(), ["button", "icon", "check"]);
}

struct Tabs;

impl Render for Tabs {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(vertical_tab("dock-notes", "Notes").on_click(|_, _| {}))
    }
}

#[gpui_kit::test]
fn tests_see_whether_a_vertical_tab_has_the_focus(cx: &mut TestAppContext) {
    let (window, _) = testing::open(cx, size(px(300.), px(300.)), |_, cx| cx.new(|_| Tabs));
    in_window(cx, window, |window, cx| window.press("tab", cx));
    // As the rig's `ids` asks it.
    let focused: Vec<_> = in_window(cx, window, |window, _| snapshots(window).iter().map(|s| s.focused()).collect());
    assert_eq!(focused, [Some(true)]);
}

#[gpui_kit::test]
fn a_tree_is_worked_with_tab_and_the_arrows(cx: &mut TestAppContext) {
    let (window, tree) = testing::open(cx, size(px(300.), px(300.)), |_, cx| {
        cx.new(|cx| {
            let mut tree = RowTree::new(cx);
            tree.set_roots(vec![TreeNode::new("tools", "Tools").children([TreeNode::new("proxy", "Proxy")])], cx);
            tree
        })
    });
    for key in ["tab", "down", "right", "down"] {
        in_window(cx, window, |window, cx| window.press(key, cx));
    }
    assert_eq!(tree.read_with(cx, |t, _| t.selected().cloned()).as_deref(), Some("proxy"));
}
