//! Flat rounded buttons: quiet grey, or filled with the accent when primary or on.

use std::rc::Rc;

use gpui_kit::component::Selectable;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::glyphs::Glyph;
use crate::theme::{RADIUS, palette};
use crate::ui::{self, UiFont as _};

type Click = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Style it like any element; `.dropdown_menu(..)` opens a menu from it.
#[derive(IntoElement)]
pub struct FlatButton {
    base: Stateful<Div>,
    label: SharedString,
    icon: Option<Glyph>,
    primary: bool,
    outlined: bool,
    background: Option<Hsla>,
    disabled: bool,
    selected: bool,
    tip: Option<SharedString>,
    bold: bool,
    click: Option<Click>,
    focus: Option<FocusHandle>,
}

impl FlatButton {
    /// `label` is shown exactly as given; the `ui::button` helpers capitalise it.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        // The 1px outline is part of the 3/21 insets, so the padding is one less.
        let base = div().id(id).flex().flex_none().items_center().justify_center().gap(px(4.)).border_1().pt(px(2.)).pb(px(2.)).pl(px(20.)).pr(px(20.)).rounded(px(RADIUS));
        let label = label.into();
        let base = base.role(Role::Button).when(!label.is_empty(), |d| d.aria_label(label.clone()));
        FlatButton { base, label, icon: None, primary: false, outlined: false, background: None, disabled: false, selected: false, tip: None, bold: true, click: None, focus: None }
    }

    /// The one button that starts its panel's main action.
    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    /// The quiet one of a pair: white inside the usual outline.
    pub fn outlined(mut self, outlined: bool) -> Self {
        self.outlined = outlined;
        self
    }

    /// A fill of its own: no outline, no hover shade.
    pub fn background(mut self, fill: Hsla) -> Self {
        self.background = Some(fill);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn icon(mut self, icon: Glyph) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        let tip = tip.into();
        if self.label.is_empty() {
            self.base = self.base.aria_label(tip.clone());
        }
        self.tip = Some(tip);
        self
    }

    /// The label in the plain face rather than bold.
    pub fn plain(mut self) -> Self {
        self.bold = false;
        self
    }

    /// The width it lays itself out at.
    pub fn natural_width(&self, cx: &App) -> f32 {
        let text = ui::text_width(&self.label, ui::font_size(), self.bold, cx).ceil();
        let icon = self.icon.as_ref().map_or(0.0, |g| g.width() + 4.0);
        text + icon + 42.0
    }

    pub fn on_click(mut self, action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.click = Some(Rc::new(action));
        self
    }
}

impl Styled for FlatButton {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for FlatButton {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }

    fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }
}

impl StatefulInteractiveElement for FlatButton {}

impl Selectable for FlatButton {
    /// A toggle that is on is drawn as a primary button.
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl DropdownMenu for FlatButton {}

impl RenderOnce for FlatButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = palette();
        let primary = self.primary || self.selected;
        let enabled = !self.disabled;
        let (fill, hover, press) = if self.outlined && enabled {
            (p.content, p.surface, p.surface_2)
        } else if let Some(c) = self.background {
            (c, c, c)
        } else if !enabled {
            let f = if primary { p.border } else { p.content };
            (f, f, f)
        } else if primary {
            (p.accent, p.accent_dark, p.accent_dark)
        } else {
            (p.surface, p.surface_2, p.surface_3)
        };
        let outline = self.outlined || (!primary && self.background.is_none());
        let fg = if !enabled {
            p.disabled_text
        } else if primary {
            white()
        } else {
            p.text
        };
        // A menu's button has no click of its own: Enter is for the menu around it to take.
        let stop = if self.click.is_some() { ui::button_stop } else { ui::tab_stop };
        let click = if enabled { self.click } else { None };
        ui::observed(stop(self.base, enabled, false), self.focus, enabled, window, cx)
            .bg(fill)
            .border_color(if outline { p.button_border } else { transparent_black() })
            .text_color(fg)
            .map(|b| if self.bold { b.bold_font() } else { b.plain_font() })
            .line_height(px(ui::font_height()))
            .when(enabled, |b| b.cursor_pointer().hover(move |s| s.bg(hover)).active(move |s| s.bg(press)))
            .when_some(self.tip, ui::tooltip)
            .when_some(click, |b, click| b.on_click(move |e, window, cx| click(e, window, cx)))
            .children(self.icon)
            .child(crate::ui::text(self.label))
    }
}
