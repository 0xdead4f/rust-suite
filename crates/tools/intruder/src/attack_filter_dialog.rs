//! The view filter and the capture filter of an attack's results.

use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use rustsuite_core::intruder::AttackFilter;
use rustsuite_ui::glyphs::{self, IconButton};
use rustsuite_ui::theme::flat_button::FlatButton;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, UiFont as _, val};

type Code = (&'static str, &'static str, fn(&mut AttackFilter) -> &mut bool);

/// Room above a group's top line for the upper half of its title.
const RISE: f32 = 10.0;

/// A figure measured at 13px, scaled to the font in use.
fn at(at13: f32) -> f32 {
    (at13 * ui::font_size() / 13.0).round()
}

fn check_height() -> f32 {
    ui::font_height() + 6.0
}

type Answer = ui::Choice<AttackFilter>;

pub struct AttackFilterDialog {
    capture: bool,
    opened: AttackFilter,
    filter: AttackFilter,
    term: Entity<InputState>,
    on_answer: Answer,
    _subs: Vec<Subscription>,
}

impl AttackFilterDialog {
    fn new(capture: bool, filter: &AttackFilter, on_answer: Answer, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let term = cx.new(|cx| ui::field_state(&filter.term, window, cx));
        let me = cx.entity().downgrade();
        let subs = vec![cx.subscribe_in(&term, window, move |_, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                let me = me.clone();
                window.defer(cx, move |window, cx| {
                    if let Some(me) = me.upgrade() {
                        Self::answer(&me, window, cx);
                        window.close_dialog(cx);
                    }
                });
            }
        })];
        AttackFilterDialog { capture, opened: filter.clone(), filter: filter.clone(), term, on_answer, _subs: subs }
    }

    fn load(&mut self, f: &AttackFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = f.clone();
        let term = f.term.clone();
        self.term.update(cx, |s, cx| s.set_value(term, window, cx));
        cx.notify();
    }

    fn read(&self, cx: &App) -> AttackFilter {
        let mut f = self.filter.clone();
        f.term = self.term.read(cx).value().to_string();
        f
    }

    fn answer(view: &Entity<Self>, window: &mut Window, cx: &mut App) {
        let (filter, then) = {
            let v = view.read(cx);
            (v.read(cx), v.on_answer.clone())
        };
        then(filter, window, cx);
    }

    fn check(&self, id: &'static str, text: &str, flag: fn(&mut AttackFilter) -> &mut bool, cx: &Context<Self>) -> ui::Check {
        let mut f = self.filter.clone();
        let on = *flag(&mut f);
        ui::check(id, text, on).on_change(val(cx, move |v: &mut Self, on: bool, _, _| *flag(&mut v.filter) = on))
    }

    /// A titled box, its top line at `line`; `parts` are placed by how far their middle is below that line.
    fn group(title: String, x: f32, line: f32, wide: f32, tall: f32, parts: Vec<AnyElement>) -> Div {
        let p = palette();
        let (w, h) = (at(wide), at(tall) + RISE);
        let title = div()
            .absolute()
            .left(px(at(6.) - 2.))
            .top(px(RISE - (ui::font_height() / 2.0).floor()))
            .px(px(2.))
            .bg(p.bg)
            .plain_font()
            .line_height(px(ui::font_height()))
            .text_color(p.text)
            .child(ui::text(title));
        div()
            .absolute()
            .left(px(at(x)))
            .top(px(at(line) - RISE))
            .w(px(w))
            .h(px(h))
            .child(div().absolute().left_0().top(px(RISE)).w(px(w)).h(px(h - RISE)).border_1().border_color(p.border))
            .children(parts)
            .child(title)
    }

    fn put(c: ui::Check, x: f32, middle: f32) -> AnyElement {
        let h = check_height();
        div().absolute().left(px(at(x))).top(px(RISE + at(middle) - (h / 2.0).floor())).child(c).into_any_element()
    }
}

impl Render for AttackFilterDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let capture = self.capture;
        let verb = if capture { "Capture" } else { "Filter" };
        let top = if capture { 49. } else { 21. };
        let tall = 117.;
        let mut x = if capture { 12. } else { 46. };
        let mut groups: Vec<AnyElement> = Vec::new();

        if capture {
            let unanswered = self.check("filter-unanswered", "Discard items without responses", |f| &mut f.discard_unanswered, cx);
            groups.push(Self::group(format!("{verb} by response type"), x, top, 224., tall, vec![Self::put(unanswered, 5., 49.)]).into_any_element());
            x += 224. + 9.;
        }

        let term = div()
            .absolute()
            .left(px(at(3.)))
            .top(px(RISE + at(35.) - (at(24.) / 2.0).floor()))
            .w(px(at(260.) - 2. * at(3.)))
            .h(px(at(24.)))
            .child(ui::field(&self.term).id("filter-term").w_full().h(px(at(24.))));
        let search = vec![
            term.into_any_element(),
            Self::put(self.check("filter-regex", "Regex", |f| &mut f.regex, cx), 5., 64.),
            Self::put(self.check("filter-case", "Case sensitive", |f| &mut f.case_sensitive, cx), 5., 90.),
            Self::put(self.check("filter-negative", "Negative search", |f| &mut f.negative, cx), 139., 90.),
        ];
        groups.push(Self::group(format!("{verb} by search term"), x, top, 260., tall, search).into_any_element());
        x += 260. + 9.;

        let codes: [Code; 4] = [
            ("filter-2xx", "2xx  [success]", |f| &mut f.show2xx),
            ("filter-3xx", "3xx  [redirection]", |f| &mut f.show3xx),
            ("filter-4xx", "4xx  [request error]", |f| &mut f.show4xx),
            ("filter-5xx", "5xx  [server error]", |f| &mut f.show5xx),
        ];
        let status = codes.iter().enumerate().map(|(k, (id, text, flag))| Self::put(self.check(id, text, *flag, cx), 5., 21.5 + 27. * k as f32)).collect();
        let status_wide = if capture { 156. } else { 144. };
        groups.push(Self::group(format!("{verb} by status code"), x, top, status_wide, tall, status).into_any_element());
        x += status_wide + 9.;

        let annotation = vec![
            Self::put(self.check("filter-notes", "Show only items with notes", |f| &mut f.notes_only, cx), 5., 49.),
            Self::put(self.check("filter-highlighted", "Show only highlighted items", |f| &mut f.highlighted_only, cx), 5., 76.),
        ];
        groups.push(Self::group(format!("{verb} by annotation"), x, top, 200., tall, annotation).into_any_element());

        let (help_title, help_body) = if capture {
            ("Capture filter", "While enabled, the capture filter determines which results are stored in the table. Excluded results are not stored and cannot be recovered.")
        } else {
            ("View filter", "The view filter hides table rows without discarding them. Clear the filter to show all results again.")
        };
        let help = IconButton::new("filter-help", glyphs::help(22., p.text))
            .tip(help_title)
            .on_click(move |_, window, cx| ui::message_dialog(window, cx, DialogKind::Info, help_title, help_body))
            .p_0()
            .absolute()
            .left(px(at(if capture { 858. } else { 11. })))
            .top(px(at(if capture { 12. } else { 13. })))
            .w(px(at(22.)))
            .h(px(at(22.)));

        let fresh = cx.listener(|v, _: &ClickEvent, window, cx| v.load(&AttackFilter::new(), window, cx));
        let hide = cx.listener(|v, _: &ClickEvent, _, cx| {
            let f = &mut v.filter;
            (f.show2xx, f.show3xx, f.show4xx, f.show5xx) = (false, false, false, false);
            cx.notify();
        });
        let revert = cx.listener(|v, _: &ClickEvent, window, cx| {
            let opened = v.opened.clone();
            v.load(&opened, window, cx);
        });
        let me = cx.entity();
        let apply = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            Self::answer(&me, window, cx);
            window.close_dialog(cx);
        };
        let buttons: [FlatButton; 5] = [
            ui::button("filter-show-all", "Show all").on_click(fresh),
            ui::button("filter-hide-all", "Hide all").on_click(hide),
            ui::button("filter-revert", "Revert changes").on_click(revert),
            ui::button("filter-cancel", "Cancel").on_click(|_, window, cx| window.close_dialog(cx)),
            ui::primary_button("filter-apply", if capture { "Save settings" } else { "Apply" }, None).on_click(apply),
        ];
        let bounds: [(f32, f32); 5] =
            if capture { [(10., 96.), (118., 91.), (221., 144.), (655., 86.), (753., 128.)] } else { [(44., 96.), (145., 91.), (241., 144.), (493., 86.), (584., 86.)] };
        let (y, h) = if capture { (189., 23.) } else { (150., 24.) };
        let buttons = buttons.into_iter().zip(bounds).map(|(b, (bx, bw))| b.p_0().absolute().left(px(at(bx))).top(px(at(y))).w(px(at(bw))).h(px(at(h))).into_any_element());

        let (w, h) = if capture { (892., 223.) } else { (681., 185.) };
        div().id("attack-filter").relative().w(px(at(w))).h(px(at(h))).bg(p.bg).children(groups).child(help).children(buttons)
    }
}

/// `then` is given the filter chosen; it is not called when the dialog is cancelled.
pub fn ask(capture: bool, filter: &AttackFilter, window: &mut Window, cx: &mut App, then: impl Fn(AttackFilter, &mut Window, &mut App) + 'static) {
    let on_answer: Answer = Rc::new(then);
    let view = cx.new(|cx| AttackFilterDialog::new(capture, filter, on_answer, window, cx));
    let title = if capture { "Intruder capture filter" } else { "Intruder view filter" };
    let width = at(if capture { 892. } else { 681. }) + 32.;
    window.open_dialog(cx, move |dialog, _, _| {
        let enter = view.clone();
        dialog
            .title(ui::text(title))
            .w(px(width))
            .bg(palette().bg)
            .overlay_closable(false)
            .on_ok(move |_, window, cx| {
                if !ui::on_close_button(window, cx) {
                    AttackFilterDialog::answer(&enter, window, cx);
                }
                true
            })
            .child(view.clone())
    });
}
