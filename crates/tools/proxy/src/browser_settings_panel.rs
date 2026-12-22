//! Settings > Browser.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;
use rustsuite_core::core::SuiteContext;
use rustsuite_core::proxy::BrowserFlags;
use rustsuite_ui::options_page::{OptionsPage, Part, build};
use rustsuite_ui::ui;

const RELAX: &str = "relax browser security while testing";
const RELAX_NOTE: &str = "Applies to the bundled browser, which runs in an isolated profile, separate from your regular browser profile. Allows \
                          cross-origin reads, mixed content, private network requests and pop-ups, so that requests the browser would otherwise \
                          block still reach the proxy. This increases coverage of the application. Takes effect the next time the browser is \
                          launched.";
const WHERE_NOTE: &str = "The browser is launched from the globe icon in the top bar or from Open browser on the Proxy tab. It uses the bundled \
                          Chromium if present, otherwise a Chromium installation found on the local host, with a dedicated profile under \
                          {profile} and the proxy's CA certificate already trusted.";

pub fn browser_settings_panel(ctx: &Arc<SuiteContext>, cx: &mut App) -> Entity<OptionsPage> {
    let s = ctx.settings().clone();
    let relax = Rc::new(Cell::new(s.get_bool(BrowserFlags::RELAX_KEY, true)));
    let mut page = OptionsPage::new("browser-settings");
    page.section(
        "Testing browser",
        vec![
            Part::Toggle(build(move |_, _| {
                let (s, on) = (s.clone(), relax.clone());
                ui::check("browser-relax", RELAX, relax.get()).on_change(move |v, window, _| {
                    on.set(v);
                    s.set_bool(BrowserFlags::RELAX_KEY, v);
                    window.refresh();
                })
            })),
            Part::text(RELAX_NOTE),
        ],
    );
    let profile = ctx.settings().get(BrowserFlags::DATA_FOLDER, &BrowserFlags::default_data_folder());
    page.section("Launching", vec![Part::text(&WHERE_NOTE.replace("{profile}", &profile))]);
    cx.new(|_| page)
}
