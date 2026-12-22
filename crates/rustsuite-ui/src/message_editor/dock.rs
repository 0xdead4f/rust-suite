//! The side dock of a response editor: a strip of tabs (Inspector, Notes) and the flyout the chosen
//! one opens.

use std::time::Duration;

use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::Editor;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use rustsuite_core::ui::DockSide;

use super::{DockPanel, MessageEditor};
use crate::glyphs::{self, Cap, Glyph, Join};
use crate::layout_icons;
use crate::settings_dialog;
use crate::theme::{self, palette};
use crate::ui;
use crate::vertical_tab::{self, vertical_tab};

const NOTES_PAUSE: Duration = Duration::from_millis(500);

/// Lines apart with chevrons pointing out (expand all), or one line with chevrons pointing in
/// (collapse all).
fn spread(apart: bool) -> Glyph {
    let key = if apart { "dock-spread-apart" } else { "dock-spread-together" };
    Glyph::new(key, 16.0, 16.0, palette().text, |g| {
        g.stroke(1.3, Cap::Round, Join::Round);
        if apart {
            g.line(2.0, 1.5, 14.0, 1.5).line(2.0, 14.5, 14.0, 14.5).poly(&[(5.5, 6.5), (8.0, 4.0), (10.5, 6.5)], false, false).poly(
                &[(5.5, 9.5), (8.0, 12.0), (10.5, 9.5)],
                false,
                false,
            );
        } else {
            g.line(2.0, 8.0, 14.0, 8.0).poly(&[(5.5, 1.5), (8.0, 4.5), (10.5, 1.5)], false, false).poly(&[(5.5, 14.5), (8.0, 11.5), (10.5, 14.5)], false, false);
        }
    })
}

impl MessageEditor {
    /// The editor draws it itself until [`MessageEditor::detach_dock`]; then its owner does.
    pub fn dock_element(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let notes = self.entry.is_some() || self.notes_keeper.is_some();
        let open = self.open_panel.filter(|panel| notes || *panel != DockPanel::Notes);
        let left = self.model.dock_side() == DockSide::Left;
        let edge = |d: Div| if left { d.border_r_1() } else { d.border_l_1() };
        let me = cx.entity().downgrade();
        let tab = |panel: DockPanel, id: &'static str, text: &str, mark: Glyph| {
            let me = me.clone();
            vertical_tab(id, text).mark(mark).selected(open == Some(panel)).on_click(move |_, cx| {
                let _ = me.update(cx, |e, cx| {
                    e.open_panel = (open != Some(panel)).then_some(panel);
                    cx.notify();
                });
            })
        };
        let mut tabs = vec![tab(DockPanel::Inspector, "dock-inspector", "Inspector", vertical_tab::inspector_mark())];
        if notes {
            tabs.push(tab(DockPanel::Notes, "dock-notes", "Notes", vertical_tab::notes_mark()));
        }
        let gear = glyphs::button("dock-gear", glyphs::gear(18.0, p.text), "Side panel settings", |window, cx| {
            settings_dialog::open(Some(window), Some("User interface > Side panel"), cx)
        });
        let strip = (!(self.inspector_only && open.is_some())).then(|| {
            edge(div())
                .flex()
                .flex_col()
                .flex_none()
                .w(px(vertical_tab::width()))
                .h_full()
                .bg(p.bg)
                .border_color(p.border)
                .child(div().flex_1().min_h_0().overflow_hidden().flex().flex_col().children(tabs))
                .child(div().flex().justify_center().pb(px(14.)).child(gear))
        });
        let flyout = open.map(|panel| self.flyout(panel, left, window, cx));
        let (first, second) = if left { (strip.map(IntoElement::into_any_element), flyout) } else { (flyout, strip.map(IntoElement::into_any_element)) };
        div().flex().flex_none().h_full().children(first).children(second).into_any_element()
    }

    /// The pane shows its entry's notes; text being typed there is left alone.
    fn load_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((entry, shown)) = &mut self.entry else { return };
        let now = entry.notes();
        if shown.as_ref() != Some(&now) {
            self.notes.update(cx, |s, cx| s.set_value(now.clone(), window, cx));
            *shown = Some(now);
        }
    }

    /// The entry takes them at once and the project once typing pauses; else the owner keeps them.
    pub(super) fn save_notes(&mut self, cx: &mut Context<Self>) {
        let text = self.notes.read(cx).value().to_string();
        if let Some((entry, shown)) = &mut self.entry {
            entry.set_notes(text.as_str());
            *shown = Some(text);
            self.notes_unwritten = true;
            self.notes_pause = Some(cx.spawn(async |e, cx| {
                cx.background_executor().timer(NOTES_PAUSE).await;
                let _ = e.update(cx, |e, _| e.write_notes());
            }));
        } else if let Some(keep) = &self.notes_keeper {
            keep(&text, cx);
        }
        cx.notify();
    }

    /// The entry's notes into the project, when they changed since they were last written.
    pub(super) fn write_notes(&mut self) {
        if !std::mem::take(&mut self.notes_unwritten) {
            return;
        }
        if let (Some((entry, _)), Some(ctx)) = (&self.entry, self.model.context()) {
            ctx.store().updated(entry);
        }
    }

    fn flyout(&mut self, panel: DockPanel, left: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let g = ui::font_growth() as f32;
        let me = cx.entity().downgrade();
        let head_mark = |id: &'static str, glyph: Glyph, tip: &str, f: fn(&mut MessageEditor, &mut Context<MessageEditor>)| {
            let me = me.clone();
            glyphs::button(id, glyph, tip, move |_, cx| {
                let _ = me.update(cx, f);
            })
            .p(px(0.))
            .w(px(27.0 + g))
            .h(px(ui::tall(22.0)))
        };
        let side_owner = me.clone();
        let side = layout_icons::create_dock_side("dock-side", if left { 0 } else { 1 }, move |i, _, cx| {
            let _ = side_owner.update(cx, |e, cx| {
                e.model.set_side_chosen(if i == 0 { DockSide::Left } else { DockSide::Right });
                cx.notify();
            });
        });
        let title = match panel {
            DockPanel::Inspector => "Inspector",
            DockPanel::Notes => "Notes",
        };
        let marks = div()
            .flex()
            .items_center()
            .child(side)
            .child(div().w(px(6.)))
            .when(panel == DockPanel::Inspector, |d| {
                d.child(head_mark("dock-expand", spread(true), "Expand all sections", |e, cx| e.expand_all(true, cx))).child(head_mark(
                    "dock-collapse",
                    spread(false),
                    "Collapse all sections",
                    |e, cx| e.expand_all(false, cx),
                ))
            })
            .child(head_mark("dock-close", glyphs::cross(16.0, p.text), "Close this panel", |e, cx| {
                e.open_panel = None;
                cx.notify();
            }));
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .w_full()
            .h(px(ui::roomy(39.0)))
            .pl(px(10.))
            .pr(px(4.))
            .bg(p.bg)
            .border_b_1()
            .border_color(p.border)
            .child(ui::heading(title))
            .child(marks);
        let content = match panel {
            DockPanel::Inspector => self.render_inspector(cx),
            DockPanel::Notes => {
                self.load_notes(window, cx);
                div()
                    .size_full()
                    .border_1()
                    .border_color(ui::grid())
                    .bg(p.content)
                    .child(
                        Editor::new(&self.notes)
                            .appearance(false)
                            .bordered(false)
                            .xsmall()
                            .font_family(theme::mono_font_family(cx))
                            .text_size(px(ui::font_size()))
                            .line_height(px(ui::font_height()))
                            .text_color(p.text)
                            .h_full(),
                    )
                    .into_any_element()
            }
        };
        let base = div().flex().flex_col().flex_none().w(px(314.0 + 15.0 * g)).h_full().bg(p.bg).border_color(p.border);
        let base = if left { base.border_r_1() } else { base.border_l_1() };
        base.child(header).child(div().flex_1().min_h_0().w_full().child(content)).into_any_element()
    }
}
