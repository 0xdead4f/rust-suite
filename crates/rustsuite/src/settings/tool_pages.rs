//! Settings > Tools > Browser.

use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::{Settings, SuiteContext, os};
use rustsuite_core::proxy::BrowserFlags;
use rustsuite_core::ui::tidy_path;
use rustsuite_ui::options_page::{self, Part, build};
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::{self as sp, Kind, PathParts, SettingsPage};
use rustsuite_ui::ui::{self, DialogKind, Growth, OptionDialog};

fn path_line(parts: &PathParts, id: &'static str) -> Part {
    let parts = parts.clone();
    Part::with(move |_, cx| {
        let text = parts.button_text.clone();
        let button = ui::sized(parts.button(id), 124.0, Growth::Text { text: &text, bold: true }, cx);
        sp::line(22.0, vec![parts.field.element(cx).into_any_element(), sp::strut(5.0), button.into_any_element()])
    })
}

/// `existing` is the pane the proxy registers, shown under these blocks.
pub fn browser(ctx: &Arc<SuiteContext>, existing: Option<AnyView>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let s = ctx.settings().clone();
    let (def, log_def) = (BrowserFlags::default_data_folder(), BrowserFlags::default_log_folder());
    let data = sp::path(&s, BrowserFlags::DATA_FOLDER, &def, true, "Select folder ...", 364.0, window, cx);
    let log = sp::path(&s, BrowserFlags::LOG_FOLDER, &log_def, true, "Select folder ...", 364.0, window, cx);
    let store = sp::check(&s, BrowserFlags::STORE_DATA, true, "Store browser data", cx);
    let no_sandbox = sp::check(&s, BrowserFlags::NO_SANDBOX, false, "Allow RustSuite's browser to run without a sandbox", cx);
    let gpu = sp::check(&s, BrowserFlags::GPU, true, "Use the GPU", cx);
    let logging = sp::check(&s, BrowserFlags::LOG, false, "Log browser communication", cx);
    cx.new(|_| {
        let mut p = SettingsPage::new("settings-browser");
        let s1 = s.clone();
        let clear_s = s.clone();
        p.block(
            "Browser data",
            Kind::User,
            Some(
                "Use this setting to control the storage of settings and history for RustSuite's browser. If you deselect this setting, you stop storing \
                 browser data, but any past data is retained.",
            ),
            Some(Rc::new(move |_, _| {
                s1.set_bool(BrowserFlags::STORE_DATA, true);
                s1.set(BrowserFlags::DATA_FOLDER, &def);
            })),
            vec![
                Part::toggle(store),
                Part::Gap(5.0),
                Part::with(|_, _| sections::caption("Browser data folder (we recommend using a dedicated folder)")),
                path_line(&data, "browser-data-folder"),
                Part::Gap(15.0),
                Part::text("Remove all files from the specified folder, including files that weren't created by RustSuite."),
                Part::Gap(5.0),
                Part::with(move |_, cx| clear_button(&clear_s, cx)),
            ],
        );
        let s2 = s.clone();
        p.block(
            "Browser running",
            Kind::Project,
            Some("Use these settings to control whether RustSuite's browser can run without a sandbox or attempt to use the GPU."),
            Some(Rc::new(move |_, _| {
                s2.set_bool(BrowserFlags::NO_SANDBOX, false);
                s2.set_bool(BrowserFlags::GPU, true);
            })),
            vec![
                Part::toggle(no_sandbox),
                Part::with(|_, _| {
                    options_page::indent(sections::caption("Note: Browsing hostile websites without the sandbox increases the risk of your local system being compromised"), 17.0)
                }),
                Part::Gap(5.0),
                Part::toggle(gpu),
            ],
        );
        let s3 = s.clone();
        p.block(
            "Browser logging",
            Kind::Project,
            Some(
                "If this setting is selected then communication with RustSuite's browser is logged to the specified folder. A new pair of log files is \
                 started each time the browser is launched.",
            ),
            Some(Rc::new(move |_, _| {
                s3.set_bool(BrowserFlags::LOG, false);
                s3.set(BrowserFlags::LOG_FOLDER, &log_def);
            })),
            vec![Part::toggle(logging), Part::Gap(5.0), Part::with(|_, _| sections::caption("Log folder")), path_line(&log, "browser-log-folder")],
        );
        if let Some(view) = existing {
            p.add_section(build(move |_, _| view.clone()));
        }
        p
    })
}

fn clear_button(s: &Arc<Settings>, cx: &App) -> impl IntoElement + use<> {
    let s = s.clone();
    ui::sized(ui::button_tip("browser-clear-all", "Clear all", "delete the browser data folder's contents"), 87.0, Growth::Text { text: "Clear all", bold: true }, cx).on_click(
        move |_, window, cx| {
            let dir = tidy_path(&s.get(BrowserFlags::DATA_FOLDER, &BrowserFlags::default_data_folder()));
            if !dir.is_dir() {
                ui::message_dialog(window, cx, DialogKind::Info, "Clear all", "The browser data folder does not exist.");
                return;
            }
            let question: SharedString = format!("Delete all contents of {}?", dir.display()).into();
            OptionDialog::new("Clear all").kind(DialogKind::Warning).buttons(&["OK", "Cancel"]).show(
                window,
                cx,
                move |_, _| div().child(ui::text(question.clone())).into_any_element(),
                move |answer, window, cx| {
                    if answer != Some(0) {
                        return;
                    }
                    let dir = dir.clone();
                    window
                        .spawn(cx, async move |cx| {
                            let cleared = cx.background_executor().spawn(async move { clear(&dir) }).await;
                            if let Err(e) = cleared {
                                let _ = cx.update(|window, cx| ui::message_dialog(window, cx, DialogKind::Info, "Message", format!("Could not clear: {e}")));
                            }
                        })
                        .detach();
                },
            );
        },
    )
}

/// Delete everything under `dir`, keeping `dir`.
fn clear(dir: &Path) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            os::remove_dir_all(entry.path())?;
        } else {
            os::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::clear;

    #[test]
    fn clear_empties_the_folder_and_keeps_it() {
        let dir = std::env::temp_dir().join(format!("rustsuite-clear-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a/b")).unwrap();
        std::fs::write(dir.join("a/b/c.txt"), "x").unwrap();
        std::fs::write(dir.join("top.txt"), "y").unwrap();
        clear(&dir).unwrap();
        assert!(dir.is_dir(), "the folder stays");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "and is empty");
        std::fs::remove_dir(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn clear_reports_what_it_could_not_delete() {
        use std::fs::{Permissions, set_permissions};
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!("rustsuite-clear-locked-{}", std::process::id()));
        let locked = dir.join("locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("kept.txt"), "x").unwrap();
        set_permissions(&locked, Permissions::from_mode(0o500)).unwrap();
        let cleared = clear(&dir);
        set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(cleared.is_err(), "a file that stays is said so");
    }
}
