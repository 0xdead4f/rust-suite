//! Settings > Tools > Intruder.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::Settings;
use rustsuite_core::intruder::IntruderSettings as Keys;
use rustsuite_ui::options_page::{self, Part};
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::{self as sp, BoundRadios, Kind, SettingsPage};
use rustsuite_ui::theme::check_icon::check_icon;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, Callback, UiFont as _};

fn wide(group: &'static str, radios: &BoundRadios, i: usize, label: &'static str) -> Part {
    let radios = radios.clone();
    Part::Toggle(Rc::new(move |_, _| {
        let p = palette();
        let on = radios.selected() == Some(i);
        let r = radios.clone();
        div()
            .id(SharedString::from(format!("intruder-{group}-{i}")))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.))
            .pt(px(3.))
            .pb(px(3.))
            .plain_font()
            .line_height(px(ui::font_height()))
            .text_color(p.text)
            .cursor_pointer()
            .on_click(move |_, window, _| {
                if r.selected() != Some(i) {
                    r.select(i);
                    window.refresh();
                }
            })
            .child(check_icon(true, on, true, false))
            .child(ui::text(ui::sentence(label)))
            .into_any_element()
    }))
}

pub fn settings_page(s: &Arc<Settings>, window: &mut Window, cx: &mut App) -> SettingsPage {
    let mut page = SettingsPage::new("intruder-settings");

    let position = sp::radios(s, Keys::SIDE_POSITION, "right", &["left", "right"], &["Left", "Right"]);
    let mode = sp::radios(s, Keys::SIDE_MODE, "auto", &["auto", "collapsed"], &["Auto-expanded when there is enough space", "Always collapsed"]);
    let restore: Callback = {
        let (s, position, mode) = (s.clone(), position.clone(), mode.clone());
        Rc::new(move |_, _| {
            s.remove(Keys::SIDE_POSITION);
            s.remove(Keys::SIDE_MODE);
            position.select(1);
            mode.select(0);
        })
    };
    let layout = Part::with(move |_, _| {
        div().flex().flex_none().child(sp::radio_group("Position", 15., &position)).child(sp::group_rule()).child(sp::radio_group("Display mode", 12., &mode))
    });
    page.block("Default Intruder side panel layout", Kind::User, Some("Use these settings to choose the default layout of the Intruder side panel."), Some(restore), vec![layout]);

    let place = sp::radios(s, Keys::AUTO_PLACE, "replace", &["replace", "append"], &["Replace base parameter value", "Append to base parameter value"]);
    let restore: Callback = {
        let (s, place) = (s.clone(), place.clone());
        Rc::new(move |_, _| {
            s.remove(Keys::AUTO_PLACE);
            place.select(0);
        })
    };
    page.restore_mark().block(
        "Automatic payload placement",
        Kind::User,
        Some("Use these settings to control whether any automatically-placed payload positions will replace or append to the existing parameter values."),
        Some(restore),
        place.parts(),
    );

    let tab = sp::radios(
        s,
        Keys::NEW_TAB,
        "default",
        &["default", "first", "last"],
        &["Use default attack configuration", "Copy configuration from first tab", "Copy configuration from last tab"],
    );
    let restore: Callback = {
        let (s, tab) = (s.clone(), tab.clone());
        Rc::new(move |_, _| {
            s.remove(Keys::NEW_TAB);
            tab.select(0);
        })
    };
    page.restore_mark().block(
        "New tab configuration",
        Kind::User,
        Some("Use these settings to control which tab configuration Intruder uses when new tabs are opened."),
        Some(restore),
        tab.parts(),
    );

    const RUNNING: [&str; 3] = ["Continue my attack in the background", "Delete my attack", "Ask me what to do each time"];
    const FINISHED: [&str; 4] = ["Save my attack to the project file", "Keep in memory", "Delete my attack", "Ask me what to do each time"];
    let running = sp::radios(s, Keys::CLOSE_RUNNING, "ask", &["background", "delete", "ask"], &RUNNING);
    let finished = sp::radios(s, Keys::CLOSE_FINISHED, "ask", &["save", "memory", "delete", "ask"], &FINISHED);
    let restore: Callback = {
        let (s, running, finished) = (s.clone(), running.clone(), finished.clone());
        Rc::new(move |_, _| {
            s.remove(Keys::CLOSE_RUNNING);
            s.remove(Keys::CLOSE_FINISHED);
            running.select(2);
            finished.select(3);
        })
    };
    let caption = |text: &'static str| Part::with(move |_, _| sections::caption(text));
    let mut parts = vec![Part::Gap(5.), caption("When closing attacks that are in progress:"), Part::Gap(5.)];
    parts.extend(RUNNING.iter().enumerate().map(|(i, label)| wide("running", &running, i, label)));
    parts.extend([Part::Gap(15.), caption("When closing finished attacks:"), Part::Gap(5.)]);
    parts.extend(FINISHED.iter().enumerate().map(|(i, label)| wide("finished", &finished, i, label)));
    page.restore_mark().block(
        "Behavior when closing result windows",
        Kind::User,
        Some("Use these settings to control Intruder's behavior when closing result windows."),
        Some(restore),
        parts,
    );

    let lists = sp::radios(s, Keys::LISTS, "builtin", &["builtin", "custom"], &["Use the built-in payload lists", "Load payload lists from a custom directory"]);
    let dir = sp::path_row(s, Keys::LISTS_DIR, "", true, "Select directory ...", window, cx);
    let restore: Callback = {
        let (s, lists) = (s.clone(), lists.clone());
        Rc::new(move |_, _| {
            s.remove(Keys::LISTS);
            s.remove(Keys::LISTS_DIR);
            lists.select(0);
        })
    };
    let mut parts = lists.parts();
    parts.push(Part::with(move |_, cx| options_page::indent(dir.row("intruder-lists-dir", cx), 22.)));
    page.block(
        "Predefined payload lists",
        Kind::User,
        Some("Use these settings to select the source of Intruder's predefined payload lists. Each text file in a custom directory is offered as a list, one payload per line."),
        Some(restore),
        parts,
    );
    page
}
