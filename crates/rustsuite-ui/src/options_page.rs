//! An options page: a scrolling column of titled sections built from [`Part`]s.

use std::rc::Rc;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::sections::{self, MARGIN, ROW_GAP};
use crate::theme::palette;
use crate::ui::{self, UiFont as _};

/// Run at each render, so a part's state lives in handles the closure captures.
pub type Build = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

pub fn build<E: IntoElement + 'static>(f: impl Fn(&mut Window, &mut App) -> E + 'static) -> Build {
    Rc::new(move |window, cx| f(window, cx).into_any_element())
}

pub fn of<E: IntoElement + Clone + 'static>(e: E) -> Build {
    Rc::new(move |_, _| e.clone().into_any_element())
}

#[derive(Clone)]
pub enum Part {
    /// A paragraph set this much lower than the column would put it. First in a section given no
    /// description, it becomes the description.
    Text(SharedString, f32),
    /// A tick box or radio on a line of its own.
    Toggle(Build),
    /// The label joins the section's shared label column.
    Row {
        label: SharedString,
        control: Build,
        suffix: Option<SharedString>,
    },
    /// First in a body, it brings the body this much closer to the description.
    Lift(f32),
    Gap(f32),
    /// The "Override options for this project only" row; `on` lights the scope badge in force.
    Override {
        on: Rc<std::cell::Cell<bool>>,
        build: Build,
    },
    /// Keeps its own width unless it is styled to fill.
    Element(Build),
}

impl Part {
    pub fn text(text: &str) -> Part {
        Part::Text(SharedString::from(text.to_string()), 0.0)
    }

    pub fn toggle<E: IntoElement + Clone + 'static>(e: E) -> Part {
        Part::Toggle(of(e))
    }

    pub fn with<E: IntoElement + 'static>(f: impl Fn(&mut Window, &mut App) -> E + 'static) -> Part {
        Part::Element(build(f))
    }

    pub fn element<E: IntoElement + Clone + 'static>(e: E) -> Part {
        Part::Element(of(e))
    }
}

pub fn field_row(label: &str, field: Build, suffix: Option<&str>) -> Part {
    Part::Row { label: SharedString::from(label.to_string()), control: field, suffix: suffix.filter(|s| !s.is_empty()).map(|s| SharedString::from(s.to_string())) }
}

fn row_element(label: &str, label_width: Option<f32>, control: AnyElement, suffix: Option<&str>) -> Div {
    let p = palette();
    div()
        .flex()
        .flex_none()
        .items_center()
        .child(ui::label(label).flex_none().h(px(ui::tall(22.))).flex().items_center().whitespace_nowrap().when_some(label_width, |d, w| d.w(px(w))))
        .child(div().flex_none().w(px(5.)))
        .child(control)
        .when_some(suffix.filter(|s| !s.is_empty()), |d, s| {
            d.child(div().flex_none().w(px(5.))).child(div().flex_none().plain_font().whitespace_nowrap().text_color(p.text).child(crate::ui::text(s.to_string())))
        })
}

pub fn indent(e: impl IntoElement, px_: f32) -> Div {
    div().pl(px(px_)).child(e)
}

struct Entry {
    title: Option<SharedString>,
    description: Option<SharedString>,
    second: Option<Build>,
    trailing: Option<Build>,
    body: Vec<Part>,
    /// An element drawn as it is, in place of a titled section.
    whole: Option<Build>,
    extra_top: f32,
}

pub struct OptionsPage {
    id: ElementId,
    entries: Vec<Entry>,
    insets: [f32; 3],
    min_width: f32,
    scroll: ScrollHandle,
}

impl OptionsPage {
    pub fn new(id: impl Into<ElementId>) -> Self {
        OptionsPage { id: id.into(), entries: Vec::new(), insets: [0.0; 3], min_width: 0.0, scroll: ScrollHandle::new() }
    }

    /// A leading text part becomes the description. Returns the section's index.
    pub fn section(&mut self, title: &str, parts: Vec<Part>) -> usize {
        self.section_full(title, None, None, None, parts)
    }

    /// `Some("")` for no description, so that a leading text part stays in the body; `second`
    /// stands under the help mark.
    pub fn section_full(&mut self, title: &str, description: Option<&str>, second: Option<Build>, trailing: Option<Build>, parts: Vec<Part>) -> usize {
        let title = ui::sentence(title);
        let mut description = description.map(|d| SharedString::from(d.to_string()));
        let mut body = Vec::new();
        for part in parts {
            if let Part::Text(t, _) = &part
                && description.is_none()
                && body.is_empty()
            {
                description = Some(t.clone());
                continue;
            }
            if !body.is_empty() {
                body.push(Part::Gap(ROW_GAP));
            }
            body.push(part);
        }
        let titled = !title.is_empty();
        self.entries.push(Entry {
            title: titled.then(|| SharedString::from(title)),
            description: description.filter(|d| !d.trim().is_empty()),
            second,
            trailing,
            body,
            whole: None,
            extra_top: 0.0,
        });
        self.entries.len() - 1
    }

    /// `section.setBorder(createCompoundBorder(Ui.pad(px, 0, 0, 0), section.getBorder()))`: the
    /// section stands `px` lower, its own padding kept.
    pub fn set_extra_top(&mut self, section: usize, px: f32) {
        if let Some(e) = self.entries.get_mut(section) {
            e.extra_top = px;
        }
    }

    pub fn set_page_insets(&mut self, top: f32, left: f32, right: f32) {
        self.insets = [top, left, right];
    }

    /// In a narrower window the page scrolls sideways.
    pub fn set_min_width(&mut self, width: f32) {
        self.min_width = width;
    }

    pub fn add_section(&mut self, whole: Build) {
        self.entries.push(Entry { title: None, description: None, second: None, trailing: None, body: Vec::new(), whole: Some(whole), extra_top: 0.0 });
    }

    pub fn scroll_to_top(&self) {
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// Scroll to where `other` stands.
    pub fn scroll_as(&self, other: &OptionsPage) {
        self.scroll.set_offset(other.scroll.offset());
    }

    /// The body of one section: its parts stacked, the labelled rows' labels in one column.
    fn body(&self, entry: &Entry, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        let label_w = entry
            .body
            .iter()
            .filter_map(|p| match p {
                Part::Row { label, .. } => Some(ui::text_width(&ui::sentence(label), ui::font_size(), false, cx).ceil()),
                _ => None,
            })
            .fold(0.0, f32::max);
        entry
            .body
            .iter()
            .map(|part| match part {
                Part::Text(t, above) => sections::text_above(t, *above).into_any_element(),
                Part::Toggle(b) => div().flex().flex_none().items_center().h(px(ui::tall(20.))).pl(px(2.)).child(b(window, cx)).into_any_element(),
                Part::Row { label, control, suffix } => row_element(label, Some(label_w), control(window, cx), suffix.as_deref()).into_any_element(),
                Part::Lift(_) => div().into_any_element(),
                Part::Gap(h) => sections::gap(*h).into_any_element(),
                Part::Override { build, .. } | Part::Element(build) => build(window, cx),
            })
            .collect()
    }

    pub fn element(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        let p = palette();
        let mut parts = Vec::new();
        for e in &self.entries {
            if let Some(whole) = &e.whole {
                parts.push(whole(window, cx));
                continue;
            }
            let body = self.body(e, window, cx);
            match &e.title {
                None => parts.push(sections::column(0.0, body).w_full().pt(px(8.)).pl(px(MARGIN)).pb(px(15.)).pr(px(MARGIN)).into_any_element()),
                Some(title) => {
                    let lift = match e.body.first() {
                        Some(Part::Lift(px)) => *px,
                        _ => 0.0,
                    };
                    let s = sections::section(title, e.description.as_deref())
                        .padding(8.0 + e.extra_top, MARGIN, 15.0, MARGIN)
                        .lift(lift)
                        .when_some(e.second.as_ref(), |s, b| s.second(b(window, cx)))
                        .when_some(e.trailing.as_ref(), |s, b| s.trailing(b(window, cx)))
                        .children(body);
                    parts.push(s.into_any_element());
                }
            }
        }
        let [top, left, right] = self.insets;
        let column = sections::page_with_rules(parts, MARGIN).pt(px(top)).pl(px(left)).pr(px(right)).when(self.min_width > 0.0, |d| d.min_w(px(self.min_width)));
        let area =
            div().id(self.id.clone()).size_full().track_scroll(&self.scroll).map(|d| if self.min_width > 0.0 { d.overflow_scroll() } else { d.overflow_y_scroll() }).child(column);
        div().relative().size_full().bg(p.bg).plain_font().child(area).vertical_scrollbar(&self.scroll).into_any_element()
    }
}

impl Render for OptionsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.element(window, cx)
    }
}
