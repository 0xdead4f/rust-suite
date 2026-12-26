//! The forms of an HTML page, filled in and submitted.

use std::collections::HashMap;

use chrono::{DateTime, Local};
use indexmap::{IndexMap, IndexSet};
use url::form_urlencoded::byte_serialize;

use super::Page;
use super::html::written;
use crate::crawler::Lead;
use crate::scanner::{Element, Html};
use crate::ui::Convert;

/// How many bytes the submissions of one page may have, with some for each. A form is sent once for each of its buttons, so
/// a page with many buttons and many fields would have no end.
const MAX_SENT: usize = 8 << 20;
const PER_LEAD: usize = 64;

struct Form<'a> {
    element: Element<'a>,
    /// Without one it goes to the base of the page.
    action: Option<String>,
    /// Whether it is sent by POST.
    post: bool,
    /// By their names, in the order of the page.
    fields: IndexMap<String, Field<'a>>,
    /// Where its buttons send it, if not to `action`, and whether by POST.
    buttons: IndexSet<(Option<String>, bool)>,
}

/// The controls of a form that share a name. The first says what is sent.
struct Field<'a> {
    first: Element<'a>,
    is_button: bool,
    /// What a user would send who changes nothing.
    values: Vec<String>,
    /// What there is to choose from.
    choices: IndexSet<String>,
}

pub(super) fn parse(page: &Page, consumed: bool, leads: &mut Vec<Lead>) -> bool {
    if !consumed && page.options.forms && page.exchange.is_html() {
        submit_all(page, &Local::now(), leads);
    }
    false
}

fn submit_all(page: &Page, now: &DateTime<Local>, leads: &mut Vec<Lead>) {
    let html = page.exchange.html();
    let base = page.base();
    let mut left = MAX_SENT;
    let written: Vec<Html> = written(html).collect();
    for mut form in std::iter::once(html).chain(&written).flat_map(forms) {
        if form.buttons.is_empty() {
            form.buttons.insert((None, form.post));
        }
        let pairs = form.pairs(now);
        let buttons = pairs.iter().filter(|(_, is_button)| *is_button).count();
        let length: usize = pairs.iter().map(|(pair, _)| pair.len() + 1).sum();
        for (action, post) in form.buttons {
            if post && !page.options.post_forms {
                continue;
            }
            let action = action.as_deref().or(form.action.as_deref()).unwrap_or(&base);
            let action = action.rsplit_once('#').map_or(action, |(before, _)| before);
            for button in 0..buttons.max(1) {
                let Some(rest) = left.checked_sub(base.len() + action.len() + length + PER_LEAD) else { return };
                left = rest;
                let body = with_button(&pairs, button);
                if post {
                    leads.extend(page.canonical(action, &base).map(|url| Lead { method: "POST".into(), body, ..Lead::get(url) }));
                } else {
                    let mark = if !action.contains('?') {
                        "?"
                    } else if action.ends_with('?') {
                        ""
                    } else {
                        "&"
                    };
                    leads.extend(page.canonical(&format!("{action}{mark}{body}"), &base).map(Lead::get));
                }
            }
        }
    }
}

/// The form as it is sent, with only one of its buttons, the `button`th.
fn with_button(pairs: &[(String, bool)], button: usize) -> String {
    let mut buttons = 0..;
    let sent = pairs.iter().filter(|(_, is_button)| !is_button || buttons.next() == Some(button));
    sent.map(|(pair, _)| pair.as_str()).collect::<Vec<_>>().join("&")
}

/// The forms of a page with all that belongs to them, which is what is in them, or names their id.
fn forms(html: &Html) -> Vec<Form<'_>> {
    let mut forms: Vec<Form> = html.elements("form").map(Form::new).collect();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    for (i, form) in forms.iter().enumerate() {
        if let Some(id) = form.element.attr("id").filter(|id| !id.is_empty()) {
            by_id.entry(id).or_insert(i);
        }
    }
    let mut started = 0;
    // Those around the element, the innermost last.
    let mut open: Vec<usize> = Vec::new();
    // The last `<select>`: where it ends, its form, and which field of that it is.
    let mut select: Option<(usize, usize, usize)> = None;
    for e in html.all() {
        while open.last().is_some_and(|form| forms[*form].element.range().end <= e.range().start) {
            open.pop();
        }
        match e.name() {
            "form" => {
                open.push(started);
                started += 1;
            }
            "option" => {
                if let Some((_, form, field)) = select.filter(|(end, ..)| e.range().start < *end) {
                    let text = || e.content().split('<').next().map(|text| Convert::html_decode(text).split_whitespace().collect::<Vec<_>>().join(" "));
                    let value = e.attr("value").or_else(text).unwrap_or_default();
                    let field = &mut forms[form].fields[field];
                    field.values.extend(e.attr("selected").map(|_| value.clone()));
                    field.choices.insert(value);
                }
            }
            "input" | "textarea" | "select" | "button" => {
                let id = e.attr("form");
                let named = id.as_ref().map(|id| by_id.get(id).copied());
                if e.name() == "button" && !matches!(kind(e).as_str(), "button" | "reset") {
                    // One in a form counts if nothing is between them.
                    let around = || open.last().copied().filter(|form| e.parent().is_some_and(|parent| parent.range().start == forms[*form].element.range().start));
                    if let Some(form) = named.filter(|_| id.as_ref().is_some_and(|id| !id.is_empty())).unwrap_or_else(around) {
                        forms[form].add_target(e);
                    }
                }
                let Some(form) = named.unwrap_or_else(|| open.last().copied()) else { continue };
                if e.name() == "select" {
                    select = forms[form].add(e, false, None, None).map(|field| (e.range().end, form, field));
                } else {
                    forms[form].add_control(e);
                }
            }
            _ => {}
        }
    }
    forms
}

/// The type of an `<input>` or `<button>`, in lower case.
fn kind(e: Element) -> String {
    e.attr("type").map_or_else(|| if e.name() == "button" { "submit" } else { "text" }.into(), |kind| kind.to_ascii_lowercase())
}

impl<'a> Form<'a> {
    fn new(element: Element<'a>) -> Self {
        let post = element.attr("method").is_some_and(|method| method.trim().eq_ignore_ascii_case("POST"));
        Form { element, action: element.attr("action"), post, fields: IndexMap::new(), buttons: IndexSet::new() }
    }

    fn add_control(&mut self, e: Element<'a>) {
        let value = e.attr("value");
        match (e.name(), kind(e).as_str()) {
            ("textarea", _) => self.add(e, false, Some(Convert::html_decode(e.content())), None),
            // Without a value it is not sent, and another control may have its name.
            (_, "submit") | ("input", "image") => value.and_then(|value| self.add(e, true, None, Some(value))),
            ("button", _) | (_, "button" | "reset") => None,
            (_, "checkbox" | "radio") => {
                let value = value.unwrap_or_else(|| "on".into());
                self.add(e, false, e.attr("checked").map(|_| value.clone()), Some(value))
            }
            _ => self.add(e, false, Some(value.unwrap_or_default()), None),
        };
    }

    /// Which field it is in. A control without a name is not sent, and in none.
    fn add(&mut self, control: Element<'a>, is_button: bool, value: Option<String>, choice: Option<String>) -> Option<usize> {
        let entry = self.fields.entry(control.attr("name").filter(|name| !name.is_empty())?);
        let index = entry.index();
        let field = entry.or_insert_with(|| Field { first: control, is_button, values: Vec::new(), choices: IndexSet::new() });
        field.values.extend(value);
        field.choices.extend(choice);
        Some(index)
    }

    /// `button` may send the form elsewhere.
    fn add_target(&mut self, button: Element) {
        let post = button.attr("formmethod").and_then(|method| ["GET", "POST"].iter().position(|known| method.eq_ignore_ascii_case(known)));
        let action = button.attr("formaction").filter(|action| !action.is_empty());
        self.buttons.insert((action, post.map_or(self.post, |post| post == 1)));
    }

    /// `name=value` of each field, encoded, and whether it is a button.
    fn pairs(&self, now: &DateTime<Local>) -> Vec<(String, bool)> {
        let encoded = |text: &str| byte_serialize(text.as_bytes()).collect::<String>();
        // A `<select>` without options has nothing to send.
        let fields = self.fields.iter().filter(|(_, field)| !(field.values.is_empty() && field.choices.is_empty()));
        let pairs = fields.flat_map(|(name, field)| {
            let name = encoded(name);
            let values = if field.is_button { field.choices.iter().cloned().collect() } else { vec![field.value(now)] };
            values.into_iter().map(move |value| (format!("{name}={}", encoded(&value)), field.is_button))
        });
        pairs.collect()
    }
}

impl Field<'_> {
    fn value(&self, now: &DateTime<Local>) -> String {
        let value = self.first.attr("value").or_else(|| match self.values.first() {
            Some(value) if self.values.len() > 1 || !value.is_empty() => Some(value.clone()),
            // The first choice often stands for none.
            _ => self.choices.get_index(1).or_else(|| self.choices.first()).cloned(),
        });
        value.filter(|value| !value.is_empty()).unwrap_or_else(|| if self.first.name() == "input" { made_up(self.first, now) } else { String::new() })
    }
}

/// What a user may write into `input`.
fn made_up(input: Element, now: &DateTime<Local>) -> String {
    let format = match kind(input).as_str() {
        "text" | "password" => "RustSuite",
        "file" => "test_file.txt",
        "number" | "range" => return input.attr("min").or_else(|| input.attr("max")).unwrap_or_else(|| "1".into()),
        "url" => "http://www.example.com",
        "email" => "foo-bar@example.com",
        "color" => "#ffffff",
        "tel" => "9999999999",
        // Without the time of day: with it the form would be another one each second, and be sent for as long as a page has it.
        "datetime" => "%Y-%m-%dT12:00:00Z",
        "datetime-local" => "%Y-%m-%dT12:00:00",
        "date" => "%Y-%m-%d",
        "time" => "12:00:00",
        "month" => "%Y-%m",
        "week" => "%G-W%V",
        _ => "",
    };
    now.format(format).to_string()
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::crawler::CrawlOptions;
    use crate::scanner::passive::testing::exchange;

    const FIELDS: &str = r#"<input type="text" name="field1" value="Text 1" /><input type="text" name="field2" value="Text 2" />"#;
    const SUBMIT: &str = r#"<input type="submit" name="submit" value="Submit" />"#;
    const SENT: &str = "field1=Text+1&field2=Text+2&submit=Submit";

    /// Each request with its body, for a page at `http://example.com{path}`.
    fn sent_at(path: &str, options: &CrawlOptions, html: &str) -> Vec<String> {
        let exchange = exchange(&format!("GET http://example.com{path} HTTP/1.1"), &format!("HTTP/1.1 200 OK\nContent-Type: text/html; charset=UTF-8\n\n{html}"));
        let mut leads = Vec::new();
        assert!(!parse(&Page::new(&exchange, options), false, &mut leads));
        leads.into_iter().map(|lead| format!("{} {} {}", lead.method, lead.url, lead.body).trim_end().to_string()).collect()
    }

    fn sent(html: &str) -> Vec<String> {
        sent_at("/", &CrawlOptions::default(), html)
    }

    #[test]
    fn only_forms_that_are_wanted_are_sent() {
        let form = |method: &str| format!("<form action=/a method={method}>{SUBMIT}</form>");
        for (consumed, content_type, forms, post_forms, method, expected) in [
            (false, "text/html", true, true, "POST", 1),
            (true, "text/html", true, true, "POST", 0),
            (false, "text/plain", true, true, "POST", 0),
            (false, "text/html", false, true, "GET", 0),
            (false, "text/html", true, false, "POST", 0),
            (false, "text/html", true, false, "GET", 1),
            (false, "text/html", true, false, "''", 1),
        ] {
            let exchange = exchange("GET / HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {content_type}\n\n{}", form(method)));
            let options = CrawlOptions { forms, post_forms, ..Default::default() };
            let mut leads = Vec::new();
            assert!(!parse(&Page::new(&exchange, &options), consumed, &mut leads));
            assert_eq!(leads.len(), expected, "{consumed} {content_type} {forms} {post_forms} {method}");
        }
        assert!(sent("<p>No forms").is_empty());
    }

    #[test]
    fn a_form_has_the_fields_after_what_is_around_it_ended() {
        let html = "<table><tr><form action=/a><td><input name=a value=1></td></tr><tr><td><input name=b value=2></td></tr></form></table><input name=c value=3>";
        assert_eq!(sent(html), ["GET http://example.com/a?a=1&b=2"]);
    }

    #[test]
    fn a_form_goes_where_it_says_by_get_unless_it_says_post() {
        for (attributes, expected) in [
            ("action=http://example.org method=GET", format!("GET http://example.org/?{SENT}")),
            ("action=http://example.org method=POST", format!("POST http://example.org/ {SENT}")),
            ("action=http://example.org method=' post '", format!("POST http://example.org/ {SENT}")),
            ("action=http://example.org method=NeitherGetNorPost", format!("GET http://example.org/?{SENT}")),
            ("action=http://example.org method=''", format!("GET http://example.org/?{SENT}")),
            ("action=http://example.org", format!("GET http://example.org/?{SENT}")),
            ("method=GET", format!("GET http://example.com/?{SENT}")),
            ("method=POST", format!("POST http://example.com/ {SENT}")),
            ("action=http://example.org#fragment method=GET", format!("GET http://example.org/?{SENT}")),
            ("action=http://example.org#fragment method=POST", format!("POST http://example.org/ {SENT}")),
            ("action=http://example.org#fragment method=NeitherGetNorPost", format!("GET http://example.org/?{SENT}")),
            ("action=http://example.org? method=GET", format!("GET http://example.org/?{SENT}")),
            ("action='http://example.org?a=b&amp;c=d' method=GET", format!("GET http://example.org/?a=b&c=d&{SENT}")),
            ("action='http://example.org?a=b&amp;' method=GET", format!("GET http://example.org/?a=b&{SENT}")),
            ("action='http://example.org?a=b?' method=GET", format!("GET http://example.org/?a=b?{SENT}")),
        ] {
            assert_eq!(sent(&format!("<form {attributes}>{FIELDS}{SUBMIT}</form>")), [expected], "{attributes}");
        }
        for method in ["GET", "POST"] {
            let html = format!(
                "<form action=http://example.org/form1 method={method}>{FIELDS}{SUBMIT}</form>\
                 <form action=mailto:a@example.org method={method}>{SUBMIT}</form>\
                 <form action=http://example.org/form2 method={method}><input name=a value=x><input name=b value=y><input type=submit name=c value=z></form>"
            );
            let mark = if method == "GET" { '?' } else { ' ' };
            assert_eq!(sent(&html), [format!("{method} http://example.org/form1{mark}{SENT}"), format!("{method} http://example.org/form2{mark}a=x&b=y&c=z")]);
        }
    }

    #[test]
    fn the_action_is_relative_to_the_base() {
        for (base, path, action, expected) in [
            ("href='http://base.example.com/'", "/", "search", "http://base.example.com/search"),
            ("href='/base/absolute/path/'", "/a/b.html", "action/relative", "http://example.com/base/absolute/path/action/relative"),
            ("href='/base/absolute/path/'", "/a/b.html", "/action/absolute", "http://example.com/action/absolute"),
            ("href='base/relative/path/'", "/a/b.html", "action/relative", "http://example.com/a/base/relative/path/action/relative"),
            ("href='base/relative/path/'", "/a/b.html", "/action/absolute", "http://example.com/action/absolute"),
            ("href=''", "/", "search", "http://example.com/search"),
            ("", "/", "search", "http://example.com/search"),
            ("href='http://base.example.com/'", "/", "https://example.com/search", "https://example.com/search"),
        ] {
            let html = |method: &str| format!("<base {base}><form action='{action}' method={method}><input name=q value=Search>{SUBMIT}</form>");
            assert_eq!(sent_at(path, &CrawlOptions::default(), &html("GET")), [format!("GET {expected}?q=Search&submit=Submit")]);
            assert_eq!(sent_at(path, &CrawlOptions::default(), &html("POST")), [format!("POST {expected} q=Search&submit=Submit")]);
        }
    }

    #[test]
    fn a_form_is_sent_once_for_each_value_of_a_button() {
        let submits = |all: &[(&str, &str)]| all.iter().map(|(name, value)| format!("<input type=submit name={name} value='{value}'>")).collect::<String>();
        let five = submits(&[("submit1", "Submit 1"), ("submit2", "Submit 2"), ("submit3", "Submit 3"), ("submit", "Submit 4"), ("submit", "Submit 5")]);
        let expected =
            ["submit1=Submit+1", "submit2=Submit+2", "submit3=Submit+3", "submit=Submit+4", "submit=Submit+5"].map(|submit| format!("field1=Text+1&field2=Text+2&{submit}"));
        assert_eq!(sent(&format!("<form action=/ method=GET>{FIELDS}{five}</form>")), expected.clone().map(|sent| format!("GET http://example.com/?{sent}")));
        assert_eq!(sent(&format!("<form action=/ method=POST>{FIELDS}{five}</form>")), expected.map(|sent| format!("POST http://example.com/ {sent}")));

        let three = submits(&[("submit", "Submit"), ("submit", "Submit 2"), ("submit3", "Submit 3")]);
        let mixed = submits(&[("c", "z"), ("submit", "Submit 2"), ("submit3", "Submit 3")]);
        let html = format!("<form action=/form1 method=POST>{FIELDS}{three}</form><form action=/form2 method=GET><input name=a value=x><input name=b value=y>{mixed}</form>");
        let expected = [
            "POST http://example.com/form1 field1=Text+1&field2=Text+2&submit=Submit",
            "POST http://example.com/form1 field1=Text+1&field2=Text+2&submit=Submit+2",
            "POST http://example.com/form1 field1=Text+1&field2=Text+2&submit3=Submit+3",
            "GET http://example.com/form2?a=x&b=y&c=z",
            "GET http://example.com/form2?a=x&b=y&submit=Submit+2",
            "GET http://example.com/form2?a=x&b=y&submit3=Submit+3",
        ];
        assert_eq!(sent(&html), expected);

        // Without a button it is sent all the same.
        assert_eq!(sent(&format!("<form action=/>{FIELDS}</form>")), ["GET http://example.com/?field1=Text+1&field2=Text+2"]);
        assert_eq!(sent(&format!("<form action=/ method=POST>{FIELDS}</form>")), ["POST http://example.com/ field1=Text+1&field2=Text+2"]);
    }

    #[test]
    fn a_button_may_send_the_form_elsewhere() {
        let fields = "<input type=text name=field1 value=field1 /><input type=text name=field2 value=field2 />";
        let all = "field1=field1&field2=field2";
        let one = |url: &str| vec![format!("GET {url}")];
        for (html, expected) in [
            (format!("<form action=/form1>{fields}<button formaction=/formaction1></button></form>"), one(&format!("http://example.com/formaction1?{all}"))),
            (
                format!("<form action=/form2>{fields}<button>Default Action</button><button formaction=/formaction2>FormAction2</button></form>"),
                vec![format!("GET http://example.com/form2?{all}"), format!("GET http://example.com/formaction2?{all}")],
            ),
            ("<form><button type=submit formaction=/emptyform></button></form>".into(), one("http://example.com/emptyform")),
            ("<form id=child><button form=child formaction=/withchildbutton></button></form>".into(), one("http://example.com/withchildbutton")),
            ("<form id=outside></form><button form=outside formaction=/withoutchildbutton></button>".into(), one("http://example.com/withoutchildbutton")),
            ("<form action=http://actionnoreset.com><button type=reset formaction=/no></button></form>".into(), one("http://actionnoreset.com/")),
            ("<form action=http://actionnobutton.com><button type=button formaction=/no></button></form>".into(), one("http://actionnobutton.com/")),
            (
                "<form id=other action=/overridden></form><form action=/own><button formaction=/override form=other></button><button type=button formaction=/no form=other></button></form>".into(),
                vec!["GET http://example.com/override".into(), "GET http://example.com/own".into()],
            ),
            ("<form><button type=submit formaction='http:// invalidurl'></button></form>".into(), Vec::new()),
            ("<form action='http:// invalidurl'><button type=submit form=missing formaction=http://valid.url.com></button></form>".into(), Vec::new()),
            ("<form><button formaction='http://totally\\invalidurl'></button></form>".into(), Vec::new()),
        ] {
            assert_eq!(sent(&html), expected, "{html}");
        }
    }

    #[test]
    fn a_button_may_send_the_form_by_another_method() {
        let fields = "<input type=text name=a value=x /><input type=text name=b value=y />";
        let c = "<input type=submit name=c value=z />";
        for (html, by_get, by_post) in [
            (format!("<form action=/form1 method=POST>{fields}<button formmethod=GET>POST to GET</button></form>"), Some("form1?a=x&b=y"), None),
            (format!("<form action=/form2 method=GET>{fields}<button formmethod=POST>GET to POST</button></form>"), None, Some("form2 a=x&b=y")),
            (format!("<form action=/form3 method=GET>{fields}{c}<button type=button formmethod=POST></button></form>"), Some("form3?a=x&b=y&c=z"), None),
            (format!("<form action=/form4 method=GET>{fields}<button type=reset formmethod=POST></button></form>"), Some("form4?a=x&b=y"), None),
            (format!("<form id=outside action=/form5 method=GET>{fields}{c}</form><button formmethod=POST form=outside></button>"), None, Some("form5 a=x&b=y&c=z")),
            (format!("<form action=/form6 method=GET>{fields}<button formmethod=INVALID>Invalid form method</button></form>"), Some("form6?a=x&b=y"), None),
            (format!("<form action=/form7 method=POST>{fields}<button formmethod=INVALID>Invalid form method</button></form>"), None, Some("form7 a=x&b=y")),
        ] {
            let get: Vec<String> = by_get.map(|sent| format!("GET http://example.com/{sent}")).into_iter().collect();
            let post = by_post.map(|sent| format!("POST http://example.com/{sent}"));
            assert_eq!(sent_at("/", &CrawlOptions { post_forms: false, ..Default::default() }, &html), get, "{html}");
            assert_eq!(sent(&html), get.into_iter().chain(post).collect::<Vec<_>>(), "{html}");
        }
    }

    #[test]
    fn controls_outside_a_form_may_belong_to_it() {
        let html = |method: &str| {
            format!(
                r#"<input form="form1" type="text" name="field1" value="Field1" /><input form="form1" type="submit" name="submit" value="Submit1" />
                <input form="" type="text" name="field1-EF" value="empty" /><input form="missing-form" type="text" name="field1-MF" value="missing" />
                <form id="form1" action="http://example.org/" method="{method}"><input type="text" name="field2" value="Field2" />
                <input form="" type="text" name="field2-EF" value="empty" /><input form="form1" type="text" name="field3" value="Field3" />
                <input type="submit" name="submit" value="Submit2" /><input form="missing-form" type="text" name="field2-MF" value="missing" /></form>
                <input form="form1" type="text" name="field4" value="Field4" /><input form="form1" type="submit" name="submit" value="Submit3" />
                <input form="missing-form" type="submit" name="submit-MF" value="missing" />"#
            )
        };
        let submits = ["Submit1", "Submit2", "Submit3"];
        assert_eq!(sent(&html("GET")), submits.map(|s| format!("GET http://example.org/?field1=Field1&field2=Field2&field3=Field3&field4=Field4&submit={s}")));
        assert_eq!(sent(&html("POST")), submits.map(|s| format!("POST http://example.org/ field1=Field1&submit={s}&field2=Field2&field3=Field3&field4=Field4")));
    }

    #[test]
    fn a_field_without_a_value_gets_one_that_fits() {
        let now = Local.with_ymd_and_hms(2016, 9, 20, 11, 19, 14).unwrap();
        for (fields, expected) in [
            ("<input name=a type=hidden>", "a="),
            ("<input name=a>", "a=RustSuite"),
            ("<input name=a type=text>", "a=RustSuite"),
            ("<input name=a type=TEXT value>", "a=RustSuite"),
            ("<input name=a type=password>", "a=RustSuite"),
            ("<input name=a type=PASSWORD value=''>", "a=RustSuite"),
            ("<input name=a type=file>", "a=test_file.txt"),
            ("<input name=a type=File>", "a=test_file.txt"),
            ("<input name=a type=number>", "a=1"),
            ("<input name=a type=number min=1>", "a=1"),
            ("<input name=a type=number max=2>", "a=2"),
            ("<input name=a type=range>", "a=1"),
            ("<input name=a type=range min=3 max=4>", "a=3"),
            ("<input name=a type=range max=4>", "a=4"),
            ("<input name=a type=url>", "a=http%3A%2F%2Fwww.example.com"),
            ("<input name=a type=email>", "a=foo-bar%40example.com"),
            ("<input name=a type=color>", "a=%23ffffff"),
            ("<input name=a type=tel>", "a=9999999999"),
            ("<input name=a type=_unknown_>", "a="),
            ("<input name=a type=datetime>", "a=2016-09-20T12%3A00%3A00Z"),
            ("<input name=a type=datetime-local>", "a=2016-09-20T12%3A00%3A00"),
            ("<input name=a type=date>", "a=2016-09-20"),
            ("<input name=a type=time>", "a=12%3A00%3A00"),
            ("<input name=a type=month>", "a=2016-09"),
            ("<input name=a type=week>", "a=2016-W38"),
            ("<input name=a type=date value=x>", "a=x"),
            ("<select name=a></select>", ""),
            ("<select name=a><option value=first>1</option></select>", "a=first"),
            ("<select name=a><option value=first>1</option><option value=last>2</option></select>", "a=last"),
            ("<select name=a><option value=first>1<option value=chosen selected=selected>2<option value=last>3</select>", "a=chosen"),
            ("<select name=a><option> One &amp;\n 1 </option></select><option>2", "a=One+%26+1"),
            ("<select name=a><option selected value=''>None<option>x</select>", "a=x"),
            ("<input name=a type=checkbox value=first><input name=a type=checkbox value=second>", "a=first"),
            ("<input name=a type=checkbox>", "a=on"),
            ("<input name=a type=radio value=m><input name=a type=radio value=f>", "a=m"),
            ("<textarea name=a></textarea>", "a="),
            ("<textarea name=a>x &lt; <b></textarea>", "a=x+%3C+%3Cb%3E"),
            ("<input name=a value=1><input name=a value=2><input name=A value=3>", "a=1&A=3"),
            ("<input value=1><input name='' value=1><input name=a type=reset value=1><input name=a type=button value=1>", ""),
            ("<button name=a value=1>x</button>", "a=1"),
            ("<button name=a>x</button><input type=submit name=b>", ""),
            ("<button name=a>x</button><input name=a value=1>", "a=1"),
            ("<input type=image name=a value=1>", "a=1"),
            ("<input name='\u{e9} b' value='~*-._&amp;=+/'>", "%C3%A9+b=%7E*-._%26%3D%2B%2F"),
            // The page that a value may be chosen for.
            (
                "<input name=f1 value=v1 type=hidden id=id1 /><input name=f2 value=\"v2\"id=\"id2\" att1=value1 /><input name=f3 value=v3 type=text />\
                 <input id=male type=radio name=gender value=m><label for=male>Male</label><input id=female type=radio name=gender value=f><input name=submit type=submit value=Submit />",
                "f1=v1&f2=v2&f3=v3&gender=m&submit=Submit",
            ),
            (
                "<input name=f1 type=hidden id=id1 /><input name=f2 id=id2 att1=value1 /><input name=f3 type=text /><input name=submit type=submit value=Submit />",
                "f1=&f2=RustSuite&f3=RustSuite&submit=Submit",
            ),
        ] {
            let exchange = exchange("GET / HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: text/html; charset=UTF-8\n\n<form method=post>{fields}</form>"));
            let mut leads = Vec::new();
            submit_all(&Page::new(&exchange, &CrawlOptions::default()), &now, &mut leads);
            assert_eq!(leads.iter().map(|lead| lead.body.as_str()).collect::<Vec<_>>(), [expected], "{fields}");
        }
    }

    #[test]
    fn a_script_may_write_forms() {
        assert_eq!(sent("<script type=text/template><form action=/a><input name=b></form></script>"), ["GET http://example.com/a?b=RustSuite"]);
    }

    #[test]
    fn a_hostile_page_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        let long = "a".repeat(100_000);
        for start in ["<form method=post>".to_string(), format!("<form id=f method=post action={long}><select name={long}>")] {
            for part in [
                "<form id=f>",
                "<form>",
                "<input name=a type=submit value=b>",
                "<button>",
                "<button></button>",
                "<button form=f>",
                "<button name=a value=b formaction=c></button>",
                "<select name=a><option>",
                "<option>b",
                "<datalist><option>",
                "<input form=f name=b>",
                "<textarea name=c>",
            ] {
                sent(&format!("{start}{}", part.repeat(10_000)));
            }
            let many: String = (0..10_000).map(|i| format!("<input name=n{i}><button name=b{i} value=c formaction=d{i}></button>")).collect();
            sent(&format!("{start}{many}"));
        }
        assert!(started.elapsed().as_secs() < 30, "{:?}", started.elapsed());
    }
}
