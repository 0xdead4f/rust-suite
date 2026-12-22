//! Settings > Tools > Repeater: the defaults every tab sends with.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rustsuite_core::core::Settings;
use rustsuite_core::repeater::RepeaterSettingsPanel as Keys;
use rustsuite_ui::options_page::Part;
use rustsuite_ui::sections;
use rustsuite_ui::settings::settings_page::{self as sp, Kind, SettingsPage};
use rustsuite_ui::ui::{self, Callback};

pub fn settings_page(s: &Arc<Settings>, window: &mut Window, cx: &mut App) -> SettingsPage {
    let mut page = SettingsPage::new("repeater-settings");
    let check = |key: &str, cx: &App| {
        let text = Keys::CHECKS.iter().find(|(k, _)| *k == key).map_or(key, |(_, t)| t);
        sp::check(s, key, Keys::default_of(key) == "true", text, cx)
    };

    for block in Keys::BLOCKS[..2].iter().copied() {
        let checks: Vec<sp::BoundCheck> = block.keys.iter().map(|k| check(k, cx)).collect();
        let restore: Callback = {
            let (s, checks) = (s.clone(), checks.clone());
            Rc::new(move |_, _| {
                Keys::restore(&s, &block);
                for (c, key) in checks.iter().zip(block.keys) {
                    c.set_selected(Keys::default_of(key) == "true");
                }
            })
        };
        page.block(block.title, Kind::Project, Some(block.description), Some(restore), checks.into_iter().map(Part::toggle).collect());
    }

    let redirects = Keys::BLOCKS[2];
    let follow = sp::radios(s, Keys::FOLLOW, Keys::default_of(Keys::FOLLOW), &Keys::FOLLOW_VALUES, &Keys::FOLLOW_LABELS);
    let (cookies, protocol) = (check(Keys::REDIRECT_COOKIES, cx), check(Keys::REDIRECT_PROTOCOL, cx));
    let restore: Callback = {
        let (s, follow, cookies, protocol) = (s.clone(), follow.clone(), cookies.clone(), protocol.clone());
        Rc::new(move |_, _| {
            Keys::restore(&s, &redirects);
            follow.select(0);
            cookies.set_selected(false);
            protocol.set_selected(false);
        })
    };
    let heading = Part::with(|_, _| {
        let g = ui::font_growth();
        sections::caption(Keys::FOLLOW_CAPTION).flex().items_center().pt(px(2.)).pb(px(if g > 0 { 1. } else { 0. })).h(px(ui::tall(15.)))
    });
    let mut parts = vec![heading, Part::Gap(6.)];
    parts.extend(follow.parts());
    parts.extend([Part::Gap(5.), Part::toggle(cookies), Part::toggle(protocol)]);
    page.block(redirects.title, Kind::Project, Some(redirects.description), Some(restore), parts);

    let streaming = Keys::BLOCKS[3];
    let timeout = sp::number(s, Keys::STREAM_TIMEOUT, 600, 6, window, cx);
    let restore: Callback = {
        let (s, timeout) = (s.clone(), timeout.clone());
        Rc::new(move |window, cx| {
            Keys::restore(&s, &streaming);
            timeout.set_text("600", window, cx);
        })
    };
    let row = Part::with(move |_, cx| {
        let field = timeout.element(cx).id("repeater-stream-timeout").when(ui::font_growth() > 0, |f| f.w(px(80.)));
        sp::labelled(Keys::TIMEOUT_LABEL, vec![field.into_any_element()])
    });
    page.block(streaming.title, Kind::Project, Some(streaming.description), Some(restore), vec![row]);
    page
}
