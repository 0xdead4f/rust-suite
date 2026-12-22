//! Settings > Suite: Temporary files location, Startup behavior and Shutdown behavior.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::{Launch, SuiteContext};
use rustsuite_core::ui::StateIO;
use rustsuite_ui::options_page::{Part, build};
use rustsuite_ui::settings::settings_page::{self as sp, Kind, PathParts, SettingsPage};

fn path_parts(parts: &PathParts, id: &'static str, cx: &App) -> Vec<AnyElement> {
    vec![parts.field.element(cx).into_any_element(), sp::strut(5.0), parts.button(id).into_any_element()]
}

pub fn temp_files(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    cx.new(|cx| {
        let s = ctx.settings().clone();
        let mut p = SettingsPage::new("settings-temp-files");
        let r = sp::radios(&s, Launch::TEMP_MODE, "default", &["default", "custom"], &["Use default system temp directory", "Use custom location:"]);
        let dir = sp::path(&s, Launch::TEMP_DIR, "", true, "Choose folder ...", 214.0, window, cx);
        let (r0, r1) = (r.clone(), r.clone());
        let rs = s.clone();
        p.block(
            "Temporary files location",
            Kind::User,
            Some("Use this setting to configure where RustSuite should store temporary files. Changes will take effect when you restart RustSuite."),
            Some(Rc::new(move |_, _| {
                rs.set(Launch::TEMP_MODE, "default");
                rs.set(Launch::TEMP_DIR, "");
            })),
            vec![
                Part::Toggle(build(move |_, _| r0.radio(0))),
                Part::with(move |_, cx| {
                    let mut parts = vec![r1.radio(1).into_any_element(), sp::strut(7.0)];
                    parts.extend(path_parts(&dir, "temp-dir", cx));
                    sp::line(22.0, parts)
                }),
            ],
        );
        p
    })
}

pub fn startup(ctx: &Arc<SuiteContext>, cx: &mut App) -> Entity<SettingsPage> {
    let s = ctx.settings().clone();
    let trust = sp::check(&s, StateIO::ALWAYS_TRUST, true, "Always trust project files", cx);
    cx.new(|_| {
        let mut p = SettingsPage::new("settings-startup");
        let rs = s.clone();
        p.restore_mark().block(
            "Unrecognized project files",
            Kind::User,
            Some(
                "Use this setting to configure whether a project file from a different installation of RustSuite should be automatically trusted or \
                 not.\nBy opting not to trust these project files, we will open the project with any potentially harmful settings removed.",
            ),
            Some(Rc::new(move |_, _| rs.set_bool(StateIO::ALWAYS_TRUST, true))),
            vec![Part::toggle(trust)],
        );
        p
    })
}

pub fn shutdown(ctx: &Arc<SuiteContext>, cx: &mut App) -> Entity<SettingsPage> {
    let s = ctx.settings().clone();
    let confirm = sp::check(&s, "suite.noConfirmClose", false, "Don't confirm before closing RustSuite", cx);
    cx.new(|_| {
        let mut p = SettingsPage::new("settings-shutdown");
        let rs = s.clone();
        p.block(
            "RustSuite's closing behavior",
            Kind::User,
            Some("Use this setting to control whether a confirmation alert appears when you close RustSuite."),
            Some(Rc::new(move |_, _| rs.set_bool("suite.noConfirmClose", false))),
            vec![Part::toggle(confirm)],
        );
        p
    })
}
