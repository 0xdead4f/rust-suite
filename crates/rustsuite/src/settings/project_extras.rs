//! Blocks added at the foot of Project > Scope and Project > Logging.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::SelectEvent;
use gpui_kit::*;
use rustsuite_core::core::{ProjectOptions, Settings, SuiteContext};
use rustsuite_ui::options_page::Part;
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::{self as sp, Kind, SettingsPage};
use rustsuite_ui::ui::{self, ComboItem};

const CHOICES: [&str; 3] = ["Ask each time", "Stop logging out-of-scope traffic", "Keep logging all traffic"];
const KEYS: [&str; 3] = ["ask", "stop", "keep"];

fn choice_index(s: &Settings) -> Option<usize> {
    let current = ProjectOptions::out_of_scope_choice(s);
    KEYS.iter().position(|k| *k == current)
}

pub(crate) fn history(p: &mut SettingsPage, ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let s = ctx.settings().clone();
    let at = choice_index(&s).unwrap_or(0);
    let on_scope = cx.new(|cx| ui::combo_state(CHOICES, Some(at), window, cx));
    let (store, choice) = (s.clone(), s.clone());
    cx.subscribe(&on_scope, move |_, e: &SelectEvent<Vec<ComboItem>>, _| {
        if let SelectEvent::Confirm(Some(v)) = e
            && let Some(i) = CHOICES.iter().position(|c| *c == v.as_ref())
        {
            store.set(ProjectOptions::OUT_OF_SCOPE_CHOICE, KEYS[i]);
        }
    })
    .detach();
    let log = sp::check(&s, ProjectOptions::LOG_OUT_OF_SCOPE, true, "Log out-of-scope traffic", cx);
    let rs = s.clone();
    p.block(
        "Out-of-scope history logging",
        Kind::Project,
        Some(
            "With out-of-scope logging disabled, the proxy still forwards all traffic but records only in-scope traffic in the history and the site \
             map, so that unrelated browser traffic to other sites is not stored in the project.",
        ),
        Some(Rc::new(move |_, _| {
            rs.set_bool(ProjectOptions::LOG_OUT_OF_SCOPE, true);
            rs.set(ProjectOptions::OUT_OF_SCOPE_CHOICE, "ask");
        })),
        vec![
            Part::toggle(log),
            Part::with(move |window, cx| {
                // The Proxy page sets the same choice.
                let at = choice_index(&choice).unwrap_or(0);
                if on_scope.read(cx).selected_value().is_none_or(|v| v.as_ref() != CHOICES[at]) {
                    on_scope.update(cx, |c, cx| c.set_selected_index(Some(IndexPath::new(at)), window, cx));
                }
                let combo = ui::combo(&on_scope).w(px(ui::combo_width(&CHOICES, cx)));
                sp::line(22.0, vec![sections::caption("When an item is added to scope:").into_any_element(), sp::strut(7.0), combo.into_any_element()])
            }),
        ],
    );
}

pub(crate) fn file(p: &mut SettingsPage, ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let s = ctx.settings().clone();
    let cap = sp::number(&s, ProjectOptions::BODY_CAP_KB, 0, 8, window, cx);
    let rs = s.clone();
    p.block(
        "Project file contents",
        Kind::Project,
        Some("Use this setting to limit how much of each response body the project file stores."),
        Some(Rc::new(move |_, _| rs.set_int(ProjectOptions::BODY_CAP_KB, 0))),
        vec![
            Part::with(move |_, cx| {
                sp::line(
                    22.0,
                    vec![
                        sections::caption("Maximum response body size:").into_any_element(),
                        sp::strut(7.0),
                        cap.element(cx).into_any_element(),
                        sp::strut(5.0),
                        sections::caption("KB").into_any_element(),
                    ],
                )
            }),
            Part::text(
                "0 stores every body in full. With a limit set, a larger response body is truncated to the limit when the project is written, and the \
                 viewer indicates this; the full length is recorded. Useful for sites that serve large downloads or media through the proxy.",
            ),
        ],
    );
}

pub(crate) fn memory(p: &mut SettingsPage, ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) {
    let s = ctx.settings().clone();
    let ws = sp::number(&s, ProjectOptions::WS_MEMORY_MB, ProjectOptions::DEFAULT_WS_MEMORY_MB, 8, window, cx);
    let w = "WebSocket frames kept in memory:";
    let width = ui::text_width(w, ui::font_size(), false, cx).ceil();
    let caption = move || sections::caption(w).w(px(width)).h(px(18.)).flex().items_center().into_any_element();
    let rs = s.clone();
    p.block(
        "Traffic kept in memory",
        Kind::Project,
        Some("Beyond this limit, the oldest WebSocket frames are discarded as new ones arrive, so that a busy connection cannot exhaust memory. 0 disables the limit."),
        Some(Rc::new(move |_, _| rs.set_int(ProjectOptions::WS_MEMORY_MB, ProjectOptions::DEFAULT_WS_MEMORY_MB))),
        vec![Part::with(move |_, cx| {
            sp::line(22.0, vec![caption(), sp::strut(7.0), ws.element(cx).into_any_element(), sp::strut(5.0), sections::caption("MB").into_any_element()])
        })],
    );
}
