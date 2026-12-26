//! Rules on what a page is made of: its scripts, links and forms, the charset it says it has, and how it has a user log in.

mod kinds;

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::Rule;
use crate::core::{HttpService, JavaPattern, lenient_base64_decode, split_url};
use crate::scanner::{Element, Exchange, Hit, Kind, Maturity, Severity, Threshold};
use kinds::*;

pub static RULES: &[Rule] = &[
    Rule { id: 10017, name: CROSS_DOMAIN_SCRIPT.name, maturity: Maturity::Release, check: cross_domain_scripts },
    Rule { id: 10026, name: PARAMETER_OVERRIDE.name, maturity: Maturity::Beta, check: parameter_override },
    Rule { id: 10040, name: MIXED_CONTENT.name, maturity: Maturity::Release, check: mixed_content },
    Rule { id: 10041, name: INSECURE_FORM_LOAD.name, maturity: Maturity::Release, check: insecure_form_load },
    Rule { id: 10042, name: INSECURE_FORM_POST.name, maturity: Maturity::Release, check: insecure_form_post },
    Rule { id: 10098, name: CROSS_DOMAIN.name, maturity: Maturity::Release, check: any_origin },
    Rule { id: 10105, name: WEAK_AUTHENTICATION.name, maturity: Maturity::Release, check: weak_authentication },
    Rule { id: 10108, name: TABNABBING.name, maturity: Maturity::Release, check: tabnabbing },
    Rule { id: 10109, name: MODERN_APP.name, maturity: Maturity::Release, check: modern_app },
    Rule { id: 10110, name: DANGEROUS_FUNCTION.name, maturity: Maturity::Beta, check: dangerous_functions },
    Rule { id: 10115, name: POLYFILL_SOURCE.name, maturity: Maturity::Release, check: polyfill_domains },
    Rule { id: 10202, name: NO_CSRF_TOKEN.name, maturity: Maturity::Release, check: csrf_tokens },
    Rule { id: 90003, name: NO_INTEGRITY.name, maturity: Maturity::Release, check: integrity },
    Rule { id: 90011, name: CHARSET_XML.name, maturity: Maturity::Release, check: charsets },
];

fn java(pattern: &str) -> Regex {
    JavaPattern::compile(pattern, JavaPattern::CASE_INSENSITIVE).expect("static pattern")
}

/// What the first of the groups that took part matched.
fn captured<'t>(pattern: &Regex, text: &'t str) -> Option<&'t str> {
    pattern.captures(text).ok()??.iter().skip(1).flatten().next().map(|m| m.as_str())
}

fn starts_with(text: &str, start: &str) -> bool {
    text.get(..start.len()).is_some_and(|t| t.eq_ignore_ascii_case(start))
}

/// The whole element, or only its start tag when nobody closed it before the next of its name. So no part of a page is
/// quoted for many elements, however they are nested.
fn whole(e: Element<'_>) -> &str {
    if has_end_tag(e) && !e.descendants().any(|d| d.name() == e.name()) { e.outer() } else { e.start_tag() }
}

fn has_end_tag(e: Element) -> bool {
    e.outer().len() > e.start_tag().len() + e.content().len()
}

/// Whether there is nothing in `text` that may not be in a URL (RFC 2396), save what `also` lets through.
fn proper(text: &str, also: impl Fn(char) -> bool) -> bool {
    text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.!~*'()%:@&=+$,;/?".contains(c) || also(c))
}

/// Whether a link leads to another host than that of the page. The port makes no difference, and a malformed link leads
/// nowhere.
fn leaves(e: &Exchange, link: &str) -> bool {
    let link = link.trim();
    let link = if link.starts_with("//") { format!("http:{link}") } else { link.into() };
    let Some((_, authority, rest)) = split_url(&link) else { return false };
    let rest = rest.split('#').next().unwrap_or_default();
    proper(authority, |c| "[]".contains(c)) && proper(rest, |_| false) && HttpService::parse(&link).is_some_and(|to| !to.host().eq_ignore_ascii_case(e.host()))
}

fn any_origin(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    const ALLOW: &str = "Access-Control-Allow-Origin";
    const READABLE: &str = "The CORS misconfiguration on the web server permits cross-domain read requests from arbitrary third party domains, using unauthenticated APIs on this \
         domain. Web browser implementations do not permit arbitrary third parties to read the response from authenticated APIs, however. This reduces the risk somewhat. This \
         misconfiguration could be used by an attacker to access data that is available in an unauthenticated manner, but which uses some other form of security, such as IP \
         address white-listing.";
    if e.header(ALLOW).as_deref() == Some("*") {
        let line = e.response_head().lines().find(|l| l.split_once(':').is_some_and(|(name, _)| name.trim().eq_ignore_ascii_case(ALLOW)));
        hits.push(CROSS_DOMAIN.hit().evidence(line.unwrap_or_default()).other(READABLE));
    }
}

fn cross_domain_scripts(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_html() {
        return;
    }
    let html = e.html();
    for script in html.elements("script") {
        let Some(src) = script.attr("src").filter(|src| leaves(e, src)) else { continue };
        // The browser checks an integrity value, whatever it is.
        if script.attr("integrity").is_none_or(|i| i.trim().is_empty()) {
            hits.push(CROSS_DOMAIN_SCRIPT.hit().param(src).evidence(whole(script)));
        }
    }
}

fn integrity(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    // A malformed address is one of who knows where, one without a scheme is on the site.
    let foreign = |url: &str| {
        let scheme = url.find([':', '/', '?', '#']).is_some_and(|i| url[i..].starts_with(':'));
        let escaped = url.split('%').skip(1).all(|part| part.len() >= 2 && part.as_bytes()[..2].iter().all(u8::is_ascii_hexdigit));
        // Brackets may be around a host and after the path, and there is one fragment.
        let path = url.split(['?', '#']).next().unwrap_or_default();
        let path = path.split_once("//").map_or(path, |(_, after)| after.split_once('/').map_or("", |(_, path)| path));
        let proper = escaped && !path.contains(['[', ']']) && proper(&url.replacen('#', "", 1), |c| "[]".contains(c) || !c.is_ascii() && !c.is_whitespace() && !c.is_control());
        !url.starts_with("data:") && (!proper || scheme && HttpService::parse(url).is_none_or(|to| to.host() != e.host()))
    };
    let html = e.html();
    for element in html.all() {
        let url = match element.name() {
            "script" => element.attr("src"),
            "link" if element.attr("rel").is_none_or(|rel| rel.to_lowercase().split(' ').any(|r| matches!(r, "stylesheet" | "preload" | "modulepreload"))) => element.attr("href"),
            _ => continue,
        };
        if url.is_some_and(|url| foreign(&url)) && element.attr("integrity").is_none() {
            hits.push(NO_INTEGRITY.hit().evidence(whole(element)));
        }
    }
}

fn mixed_content(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    const LOADED: [&str; 7] = ["src", "background", "classid", "codebase", "data", "icon", "usemap"];
    /// Whether these are mixed content is open to debate.
    const SENT: [&str; 2] = ["action", "formaction"];
    if !e.is_https() || !e.is_html() {
        return;
    }
    let html = e.html();
    let (mut first, mut all, mut scripts) = (None, String::new(), false);
    for element in html.all() {
        let attributes: Vec<_> = element.attrs().filter(|(_, url)| starts_with(url, "http:")).collect();
        for name in LOADED.iter().chain(SENT.iter().filter(|_| threshold < Threshold::High)) {
            let Some((_, url)) = attributes.iter().find(|(n, _)| n == name) else { continue };
            scripts |= element.name() == "script" && *name == "src";
            all += &format!("tag={} {name}={url}\n", element.name());
            first.get_or_insert_with(|| url.clone());
        }
    }
    let Some(first) = first else { return };
    let mut hit = MIXED_CONTENT.hit().evidence(first).other(all);
    if scripts {
        (hit.name, hit.risk) = ("Secure Pages Include Mixed Content (Including Scripts)".into(), Severity::Medium);
    }
    hits.push(hit);
}

/// By the Content-Type alone, which has to be in lower case.
fn is_page(e: &Exchange) -> bool {
    e.header("Content-Type").is_some_and(|t| t.contains("text/html") || t.contains("application/xhtml"))
}

fn insecure_form_load(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_https() {
        forms_to(e, "https://", &INSECURE_FORM_LOAD, "The response to the following request over HTTP included an HTTPS form tag action attribute value:", hits);
    }
}

fn insecure_form_post(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if e.is_https() {
        forms_to(e, "http://", &INSECURE_FORM_POST, "The response to the following request over HTTPS included an HTTP form tag action attribute value:", hits);
    }
}

fn forms_to(e: &Exchange, scheme: &str, kind: &'static Kind, what: &str, hits: &mut Vec<Hit>) {
    if e.status() != 200 || !is_page(e) {
        return;
    }
    let html = e.html();
    for form in html.elements("form") {
        let action = form.attr("action").unwrap_or_default();
        if starts_with(action.trim(), scheme) {
            hits.push(kind.hit().evidence(action.trim()).other(format!("{what}\n\n{}\nThe context was:\n\n{}", e.url(), whole(form))));
        }
    }
}

fn tabnabbing(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_html() {
        return;
    }
    let html = e.html();
    let open = html.elements("a").chain(html.elements("area")).find(|link| {
        let rel = link.attr("rel").unwrap_or_default().to_lowercase();
        rel.contains("opener")
            && !rel.contains("noopener")
            && link.attr("target").is_some_and(|t| threshold < Threshold::High || t.eq_ignore_ascii_case("_blank"))
            && link.attr("href").is_some_and(|href| leaves(e, &href))
    });
    hits.extend(open.map(|link| TABNABBING.hit().evidence(whole(link))));
}

/// The domains, and an address on each.
static POLYFILL: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    ["polyfill.io/", "bootcss.com/", "bootcdn.net/", "staticfile.net/", "staticfile.org/", "unionadjs.com/", "xhsbpza.com/", "union.macoms.la/", "newcrbpc.com/"]
        .map(|domain| (domain, java(&format!(r"http[s]?://.*{domain}.*\w"))))
        .into()
});

fn polyfill_domains(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_html() {
        return;
    }
    let html = e.html();
    let before = hits.len();
    for script in html.elements("script") {
        let Some(src) = script.attr("src") else { continue };
        let from = POLYFILL.iter().filter(|(_, url)| matches!(url.find(&src), Ok(Some(m)) if m.range() == (0..src.len())));
        hits.extend(from.map(|_| POLYFILL_SOURCE.hit().param(&src).evidence(whole(script))));
    }
    if hits.len() > before {
        return;
    }
    // A script may load another.
    for script in html.elements("script").map(Element::content) {
        let lower = script.to_ascii_lowercase();
        let mention = POLYFILL.iter().filter(|(domain, _)| lower.contains(domain)).find_map(|(_, url)| url.find(script).ok()?);
        hits.extend(mention.map(|m| POLYFILL_MENTION.hit().evidence(m.as_str())));
    }
}

fn charsets(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static DECLARATION: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r#"(?i)<\?xml\s(?:(?:[^>]*\s)?encoding\s*=\s*["']([^"'>]*)[^>]*|[^>]*)\?>"#).expect("static pattern"));

    let Some(header) = super::user_input::charset(e) else { return };
    let mut compare = |kind: &'static Kind, what: &str, one: &str, other: &str| {
        if !one.eq_ignore_ascii_case(other) {
            hits.push(kind.hit().other(format!("There was a charset mismatch between {what}: [{one}] and [{other}] do not match.")));
        }
    };
    if is_page(e) {
        let html = e.html();
        let (mut in_type, mut in_meta) = (String::new(), String::new());
        for meta in html.elements("meta") {
            if in_meta.trim().is_empty() {
                in_meta = meta.attr("charset").unwrap_or_default();
            }
            if meta.attr("http-equiv").is_some_and(|h| h.eq_ignore_ascii_case("content-type"))
                && let Some(content) = meta.attr("content")
            {
                in_type = content.trim().split_once("charset=").map_or_else(String::new, |(_, charset)| charset.into());
            }
        }
        if threshold == Threshold::Low && !in_type.is_empty() && !in_meta.is_empty() {
            compare(&CHARSET_METAS, "the META charset and the META content-type encoding declaration", &in_meta, &in_type);
        }
        if !in_type.is_empty() {
            compare(&CHARSET_META_TYPE, "the HTTP Header and the META content-type encoding declarations", &header, &in_type);
        }
        if !in_meta.is_empty() {
            compare(&CHARSET_META, "the HTTP Header and the META charset encoding declaration", &header, &in_meta);
        }
    } else if let Some(declaration) = DECLARATION.captures(e.body()) {
        let first = declaration.get(0).is_some_and(|d| d.start() == 0);
        if first || e.is_xml() || e.html().doctypes().next().is_some_and(|d| d.to_lowercase().contains("xhtml")) {
            // One that names no encoding does not match either.
            compare(&CHARSET_XML, "the HTTP Header and the XML encoding declaration", &header, declaration.get(1).map_or("null", |encoding| encoding.as_str()));
        }
    }
}

const CSRF_TOKENS: [&str; 16] = [
    "anticsrf",
    "CSRFToken",
    "__RequestVerificationToken",
    "csrfmiddlewaretoken",
    "authenticity_token",
    "OWASP_CSRFTOKEN",
    "anoncsrf",
    "csrf_token",
    "_csrf",
    "_csrfSecret",
    "__csrf_magic",
    "CSRF",
    "_token",
    "_csrf_token",
    "_csrfToken",
    "_xsrf",
];

fn is_csrf_token(name: &str) -> bool {
    let name = name.to_lowercase();
    CSRF_TOKENS.iter().any(|token| name.contains(&token.to_lowercase()))
}

fn csrf_tokens(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    // At a high threshold it is only for what is in the scope of a context, and there are none.
    if threshold == Threshold::High || !e.is_html() {
        return;
    }
    let html = e.html();
    // Where the tokens are, in order.
    let tokens: Vec<usize> =
        html.elements("input").filter(|input| ["id", "name"].iter().any(|n| input.attr(n).is_some_and(|v| is_csrf_token(&v)))).map(|input| input.range().start).collect();
    let forms: Vec<Element> = html.elements("form").collect();
    for (i, &form) in forms.iter().enumerate() {
        let get = form.attr("method").is_none_or(|m| m.eq_ignore_ascii_case("GET"));
        // A form with nothing around it is hardly one of a page.
        if get && threshold != Threshold::Low || form.parent().is_none() {
            continue;
        }
        // One that nobody closed goes up to the next.
        let Range { start, end } = form.range();
        let end = if has_end_tag(form) { end } else { forms.get(i + 1).map_or(end, |next| next.range().start.min(end)) };
        if tokens.get(tokens.partition_point(|at| *at < start)).is_some_and(|at| *at < end) {
            continue;
        }
        // Those before a form in this one: nested ones would be read over and over.
        let mut names = BTreeMap::new();
        for input in form.descendants().take_while(|d| d.name() != "form").filter(|d| d.name() == "input") {
            if let Some(name) = input.attr("id").or_else(|| input.attr("name")) {
                names.entry(name.to_lowercase()).or_insert(name);
            }
        }
        let names = names.into_values().collect::<Vec<_>>().join("\" \"");
        hits.push(NO_CSRF_TOKEN.hit().evidence(form.start_tag()).other(format!(
            "No known Anti-CSRF token [{}] was found in the following HTML form: [Form {}: \"{names}\" ].",
            CSRF_TOKENS.join(", "),
            i + 1
        )));
    }
}

fn modern_app(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    const NO_LINKS: &str = "No links have been found while there are scripts, which is an indication that this is a modern web application.";
    const NO_HREF: &str = "Links have been found that do not have traditional href attributes, which is an indication that this is a modern web application.";
    const SELF: &str = "Links have been found with a target of '_self' - this is often used by modern frameworks to force a full page reload.";
    const NO_SCRIPT: &str = "A noScript tag has been found, which is an indication that the application works differently with JavaScript enabled compared to when it is not.";
    if !e.is_html() {
        return;
    }
    let html = e.html();
    let sign = if html.elements("a").next().is_none() {
        html.elements("script").next().map(|script| (script, NO_LINKS))
    } else {
        html.elements("a").find_map(|a| {
            let to_itself = a.attr("href").is_none_or(|href| href.is_empty() || href == "#");
            let reloads = || a.attr("target").as_deref() == Some("_self");
            if to_itself { Some((a, NO_HREF)) } else { reloads().then_some((a, SELF)) }
        })
    };
    let sign = sign.or_else(|| html.elements("noscript").next().map(|n| (n, NO_SCRIPT)));
    hits.extend(sign.map(|(element, why)| MODERN_APP.hit().evidence(whole(element)).other(why)));
}

fn weak_authentication(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static USERNAME: LazyLock<Regex> = LazyLock::new(|| JavaPattern::compile(r#".*username="([^"]+)".*"#, 0).expect("static pattern"));
    if e.is_https() {
        return;
    }
    for value in e.request.headers("Authorization") {
        let Some((mechanism, rest)) = value.split_once(' ') else { continue };
        let revealing = |user: &str, what: &str, secret: &str| {
            format!("[{}] [{}] uses insecure authentication mechanism [{mechanism}], revealing username [{user}] and {what} [{secret}].", e.request.method(), e.url())
        };
        if mechanism.eq_ignore_ascii_case("basic") {
            let credentials = rest.trim_end_matches(' ');
            if credentials.is_empty() || credentials.contains(' ') {
                continue;
            }
            let decoded = lenient_base64_decode(credentials).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let (user, password) = match decoded.as_deref() {
                Some(text) => text.split_once(':').map_or((text, None), |(user, password)| (user, Some(password))),
                None => ("null", None),
            };
            let risk = if password.is_some() { Severity::High } else { Severity::Medium };
            hits.push(Hit { risk, ..CREDENTIALS_CAPTURED.hit() }.other(revealing(user, "password", password.unwrap_or("null"))));
        } else if mechanism.eq_ignore_ascii_case("digest")
            && let Some(user) = captured(&USERNAME, rest)
        {
            hits.push(CREDENTIALS_CAPTURED.hit().other(revealing(user, "additional information", rest)));
        }
    }
    for asked in e.headers("WWW-Authenticate") {
        let lower = asked.to_lowercase();
        if lower.contains("basic") || lower.contains("digest") {
            hits.push(WEAK_AUTHENTICATION.hit().evidence(format!("www-authenticate: {asked}")));
        }
    }
}

/// Calls of the functions. The first of them that is there is told, not the first in the text.
static FUNCTIONS: LazyLock<Vec<regex::Regex>> = LazyLock::new(|| {
    [
        "bypassSecurityTrustHtml",
        "bypassSecurityTrustScript",
        "bypassSecurityTrustStyle",
        "bypassSecurityTrustUrl",
        "bypassSecurityTrustResourceUrl",
        "trustAsHtml",
        "sce(?u:.)trustAsHtml",
        "eval",
        "evalAsync",
    ]
    .map(|name| regex::Regex::new(&format!(r"(?i-u:\b\$?{name})[ \t\n\x0B\x0C\r]{{0,5}}\(")).expect("static pattern"))
    .into()
});

fn dangerous_functions(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let mut search = |text: &str| {
        let call = FUNCTIONS.iter().find_map(|f| f.find(text));
        hits.extend(call.map(|c| DANGEROUS_FUNCTION.hit().evidence(c.as_str())));
        call.is_some()
    };
    if e.is_html() {
        let html = e.html();
        html.elements("script").any(|script| search(whole(script)));
    } else if e.is_javascript() {
        search(e.body());
    }
}

fn parameter_override(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if threshold != Threshold::Low {
        return;
    }
    let html = e.html();
    let form = html.elements("form").find(|form| form.attr("action").is_none_or(|action| action.is_empty()));
    hits.extend(form.map(|form| PARAMETER_OVERRIDE.hit().evidence(form.start_tag())));
}

#[cfg(test)]
mod tests {
    use super::super::testing::{exchange, hits_at};
    use super::*;
    use crate::scanner::Confidence;
    use Threshold::{High, Low, Medium};

    const HTTPS: &str = "GET https://www.example.com/test/ HTTP/1.1";
    const HTTP: &str = "GET http://www.example.com/test/ HTTP/1.1";

    fn hits_of(id: u32, threshold: Threshold, request: &str, response: &str) -> Vec<Hit> {
        hits_at(RULES.iter().find(|r| r.id == id).unwrap(), threshold, request, response)
    }

    /// The evidence of each hit in a page of type `text/html`.
    fn seen(id: u32, threshold: Threshold, request: &str, body: &str) -> Vec<String> {
        hits_of(id, threshold, request, &html(body)).into_iter().map(|h| h.evidence).collect()
    }

    fn html(body: &str) -> String {
        format!("HTTP/1.1 200 OK\nServer: Apache-Coyote/1.1\nContent-Type: text/html;charset=ISO-8859-1\n\n{body}")
    }

    #[test]
    fn any_origin_may_read_what_a_star_allows() {
        for (header, evidence) in [
            ("", None),
            ("access-control-allow-origin: \n", None),
            ("access-control-allow-origin: UnrecognisedValue\n", None),
            ("access-control-allow-origin: *\n", Some("access-control-allow-origin: *")),
            ("X-Of: access-control-allow-origin\nACCESS-CONTROL-ALLOW-ORIGIN: *\n", Some("ACCESS-CONTROL-ALLOW-ORIGIN: *")),
        ] {
            let hits = hits_of(10098, Medium, "GET http://example.com/ HTTP/1.1", &format!("HTTP/1.1 200 OK\n{header}\n"));
            assert_eq!(hits.iter().map(|h| h.evidence.as_str()).collect::<Vec<_>>(), Vec::from_iter(evidence), "{header}");
            assert!(hits.iter().all(|h| h.other.contains("CORS misconfiguration") && (h.risk, h.confidence) == (Severity::Medium, Confidence::Firm)));
        }
    }

    #[test]
    fn a_script_of_another_domain_is_told_unless_the_browser_checks_it() {
        let own = r#"<script src="https://www.example.com/script1"/>"#;
        for (scripts, src) in [
            ("", None),
            (r#"<script src="https://www.example.com/script2"/>"#, None),
            (r#"<script src="https://www.otherDomain.com/script2"/>"#, Some("https://www.otherDomain.com/script2")),
            (r#"<script src="https://www.otherDomain.com/script2" integrity="12345678"/>"#, None),
            (r#"<script src="https://www.otherDomain.com/script2" integrity=""/>"#, Some("https://www.otherDomain.com/script2")),
            (r#"<script src="//cdn.net/a.js"></script>"#, Some("//cdn.net/a.js")),
            (r#"<script src="http://WWW.example.com:8080/a.js"></script>"#, None),
            (r#"<script src="/a.js"></script><script src="./a.js"></script><script src="a//b.js"></script><script>1</script>"#, None),
            (r#"<script src="https://cdn.net/{{version}}/a.js"></script>"#, None),
        ] {
            for threshold in [Low, Medium] {
                let hits = hits_of(10017, threshold, HTTPS, &html(&format!("<html><head>{own}{scripts}</head></html>")));
                assert_eq!(hits.iter().map(|h| (h.param.as_str(), h.evidence.as_str())).collect::<Vec<_>>(), Vec::from_iter(src.map(|s| (s, scripts))), "{scripts}");
            }
        }
        let script = "HTTP/1.1 200 OK\nContent-Type: application/javascript\n\n/* Sample usage:\n<script src=\"http://code.jquery.com/jquery-1.8.2.min.js\"></script> */";
        assert_eq!(hits_of(10017, Medium, HTTPS, script), []);
    }

    #[test]
    fn what_another_host_serves_needs_an_integrity_attribute() {
        let style = |rel: &str| format!(r#"<link rel="{rel}" href="https://site53.example.net/style.css">"#);
        let one = |tag: &str| (tag.to_string(), true);
        let none = |tag: &str| (tag.to_string(), false);
        let mut cases = vec![
            none("<link href=\"https://site53.example.net/style.css\"\n      integrity=\"sha384-c2hhMzg0LSsv\"\n      >"),
            one(r#"<script src="https://some.cdn.example.com/v1.0/include.js"></script>"#),
            one(r#"<link href="https://site53.example.net/style.css">"#),
            none("<script src=\"https://analytics-r-us.example.com/v1.0/include.js\"\n        integrity=\"sha384-c2hhMzg0LU1C\"\n        ></script>"),
            one(r#"<script src="https://some.cdn.com/v1.0/include.js"></script>"#),
            none(r#"<script src="https://example.com/v1.0/include.js"></script><link href="http://example.com/v1.0/style.css"></script>"#),
            one(r#"<script src="https://subdomain.example.com/v1.0/include.js"></script>"#),
            none(r#"<link href="/dashboard/stylesheets/normalize.css" rel="stylesheet" type="text/css" />"#),
            none(r#"<script>js.src = "//connect.facebook.net/en_US/all.js#xfbml=1&appId=277385395761685";</script>"#),
            one(r#"<script src="https://in(){}\#~&/v1.0/include.js"></script>"#),
            none(r#"<script src="data:,"></script><link href="data:,">"#),
            none(r#"<script src="//cdn.net/a.js"></script>"#),
            one(r#"<script src="/a.js?width=100%"></script>"#),
            one(r#"<script src="/pages/[id].js"></script>"#),
            none(r#"<script src="http://example.com/a.js?ids[]=1#[2]"></script>"#),
            one(r#"<script src="blob:https://example.com/1"></script>"#),
        ];
        cases.extend(["stylesheet", "STYLESHEET", "STYLEsheet", "alternate stylesheet", "preload", "modulepreload"].map(|rel| (style(rel), true)));
        cases.extend(["dns-prefetch", "DNS-PREFETCH", "DNS-prefetch", "canonical"].map(|rel| (style(rel), false)));
        for (tags, missing) in cases {
            // It is not said to be a page.
            let hits = hits_of(90003, Medium, "GET http://example.com/ HTTP/1.1", &format!("HTTP/1.1 200 OK\n\n<html><head>{tags}</head><body></body></html>"));
            assert_eq!(hits.iter().map(|h| (h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(), Vec::from_iter(missing.then_some((tags.as_str(), ""))), "{tags}");
        }
    }

    #[test]
    fn a_secure_page_with_insecure_content_is_told_once() {
        let script = r#"<script src="http://example.com/script.js"></script>"#;
        assert_eq!(seen(10040, Medium, HTTP, script), [""; 0]);
        for body in ["", r#"<script src="https://example.com/script.js"></script>"#, r#"<tag unknown="http://example.com/file" />"#] {
            assert_eq!(seen(10040, Medium, HTTPS, body), [""; 0], "{body}");
        }
        assert_eq!(hits_of(10040, Medium, HTTPS, "HTTP/1.1 200 OK\nContent-Type: text/javascript\n\n/** <img src=\"http://www.gravatar.com/avatar/{{hash}}\"/> */"), []);
        for (name, at_high) in [("src", 1), ("background", 1), ("classid", 1), ("codebase", 1), ("data", 1), ("icon", 1), ("usemap", 1), ("action", 0), ("formaction", 0)] {
            let page = html(&format!("<tag {name}=\"http://example.com/file\" />"));
            let expected = MIXED_CONTENT.hit().evidence("http://example.com/file").other(format!("tag=tag {name}=http://example.com/file\n"));
            assert_eq!(hits_of(10040, Medium, HTTPS, &page), [expected]);
            assert_eq!(hits_of(10040, High, HTTPS, &page).len(), at_high, "{name}");
        }
        for (more, other) in [("", ""), ("\n<img src=\"http://example.com/image.png\" />", "tag=img src=http://example.com/image.png\n")] {
            let hits = hits_of(10040, Medium, HTTPS, &html(&format!("{script}{more}")));
            let other = format!("tag=script src=http://example.com/script.js\n{other}");
            assert_eq!(hits.iter().map(|h| (h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(), [("http://example.com/script.js", other.as_str())]);
            assert_eq!((&*hits[0].name, hits[0].risk, hits[0].confidence), ("Secure Pages Include Mixed Content (Including Scripts)", Severity::Medium, Confidence::Firm));
        }
    }

    #[test]
    fn a_form_between_a_secure_and_an_insecure_page_is_told() {
        let page = |status: u32, content_type: &str, scheme: &str| {
            format!("HTTP/1.1 {status} OK\n{content_type}\n<html><form name=\"someform\" action=\" {scheme}://example.com/processform\"></form</html>")
        };
        let html = "Content-Type: text/html\n";
        for (id, from, to) in [(10041, "http", "https"), (10042, "https", "http")] {
            let run = |from: &str, response: &str| hits_of(id, Medium, &format!("GET {from}://example.com/a?b HTTP/1.1"), response);
            for (from, response) in [
                (to, page(200, html, to)),
                (from, page(406, html, to)),
                (from, page(200, "Content-Type: application/json\n", to)),
                (from, page(200, "", to)),
                (from, page(200, html, from)),
            ] {
                assert_eq!(run(from, &response), [], "{id} {from} {response}");
            }
            let hits = run(from, &page(200, html, to));
            assert_eq!(hits.iter().map(|h| h.evidence.clone()).collect::<Vec<_>>(), [format!("{to}://example.com/processform")]);
            let context = format!("\n\n{from}://example.com/a?b\nThe context was:\n\n<form name=\"someform\" action=\" {to}://example.com/processform\"></form</html>");
            assert!(hits[0].other.ends_with(&context), "{}", hits[0].other);
        }
    }

    #[test]
    fn a_link_to_another_domain_that_lets_it_open_the_page_is_told_once() {
        let a = |host: &str, rest: &str| format!(r#"<a href="http://www.{host}"{rest}>link</a>"#);
        let (blank, opener) = (r#" rel="opener" target="_blank""#, r#" target="_blank" rel="opener""#);
        let area = |href: &str| format!(r#"  <area shape="circle" coords="90,58,3" href="{href}" rel="opener" target="_blank" alt="Mercury">"#);
        let own = area("https://www.example.com/sun.html");
        let far = area("https://www.example.com2/mercur.html");
        for (body, evidence) in [
            (a("example.com", r#" target="_blank""#), None),
            (String::new(), None),
            (a("example.com", ""), None),
            (a("example3.com/page1", blank), Some(a("example3.com/page1", blank))),
            (a("example2.com", blank), Some(a("example2.com", blank))),
            (a("example2.com", r#" rel="opener" target="other""#), Some(a("example2.com", r#" rel="opener" target="other""#))),
            (format!(r##" <img src="planets.gif" usemap="#planetmap"><map name="planetmap">{own}{far}{own}</map> "##), Some(far.trim().into())),
            (format!(r#"<map name="planetmap">{own}{}{own}</map>"#, area("mercur.html")), None),
            (a("example.com", blank).repeat(6), None),
            (a("example2.com", blank).repeat(6), Some(a("example2.com", blank))),
            (a("example2.com", r#" target="_blank" rel="noopener noreferrer""#), None),
            (a("example2.com", r#" target="_blank" rel="noreferrer noopener""#), None),
            (
                [("1", ""), ("2", ""), ("3", r#" rel="opener" target="other""#), ("4", r#" target="_blank" rel="noopener""#), ("5", r#" target="_blank""#)]
                    .map(|(n, rest)| a(&format!("example.com/{n}"), rest))
                    .concat(),
                None,
            ),
            (
                a("example2.com/1", "") + &a("example.com/2", "") + &a("example2.com/4", r#" target="_blank" rel="noopener noreferrer""#) + &a("example2.com/6", opener),
                Some(a("example2.com/6", opener)),
            ),
            ("<a>link</a><area>area</area>".into(), None),
        ] {
            assert_eq!(seen(10108, Medium, HTTPS, &format!("<html>{body}</html>")), Vec::from_iter(evidence), "{body}");
        }
        assert_eq!(seen(10108, High, HTTPS, &a("example2.com", r#" rel="opener" target="other""#)), [""; 0]);
        assert_eq!(seen(10108, High, HTTPS, &a("example2.com", blank)).len(), 1);
        assert_eq!(hits_of(10108, Medium, HTTPS, &format!("HTTP/1.1 200 OK\nContent-Type: text/plain; charset=us-ascii\n\n{}", a("example2.com", blank))), []);
    }

    #[test]
    fn a_script_of_a_polyfill_domain_is_told_wherever_it_is_named() {
        assert_eq!(seen(10115, Medium, HTTP, "<html></html>"), [""; 0]);
        let own = |n: u32| format!(r#"<script src="https://www.example.com/script{n}"/>"#);
        assert_eq!(seen(10115, Medium, HTTPS, &format!("<html><head>{}{}</head></html>", own(1), own(2))), [""; 0]);
        for domain in [
            "https://polyfill.io",
            "https://bootcdn.net",
            "https://bootcss.com",
            "https://staticfile.net",
            "https://staticfile.org",
            "https://unionadjs.com",
            "https://xhsbpza.com",
            "https://union.macoms.la",
            "https://newcrbpc.com",
            "http://io.bootCdn.net",
            "http://xxx.bOoTcSs.com",
            "http://bootCdn.net",
            "http://bOoTcSs.com",
            "hTTP://staticfile.net",
            "Http://StaticFile.org",
            "http://unionAdjs.com",
            "http://xhsbpza.com",
            "http://aaa.union.macoms.LA",
            "http://union.macoms.LA",
            "HTTP://aa.bb.cc.newcrbpc.com",
            "HTTP://newcrbpc.com",
        ] {
            let script = format!(r#"<script src="{domain}/script2"/>"#);
            for between in ["", "</head><body>"] {
                let hits = hits_of(10115, Medium, HTTPS, &html(&format!("<html><head>{}{between}{script}</html>", own(1))));
                assert_eq!(hits, [POLYFILL_SOURCE.hit().param(format!("{domain}/script2")).evidence(&script)]);
            }
            let hits = hits_of(10115, Medium, HTTPS, &html(&format!("<html><head>{}</head><body><script> // {domain}/v3/polyfill.min.js</script></body></html>", own(1))));
            assert_eq!(hits, [POLYFILL_MENTION.hit().evidence(format!("{domain}/v3/polyfill.min.js"))]);
        }
    }

    #[test]
    fn charsets_that_differ_are_told() {
        let (header, content_type, meta) =
            ("the HTTP Header and the META charset encoding declaration", "<meta http-equiv='Content-Type' content='charset=", "<meta charset='ISO-123' />");
        let differ = |kind: &'static Kind, what: &str, one: &str| kind.hit().other(format!("There was a charset mismatch between {what}: [{one}] and [ISO-123] do not match."));
        let page = |head: &str| format!("<html><head>{head}</head></html>");
        let utf8 = "text/html;charset=UTF-8";
        let xml = |encoding: &str| format!("<?xml version='1.0' encoding='{encoding}'?><zap></zap>");
        let wrong = || differ(&CHARSET_META, header, "UTF-8");
        for (threshold, kind, body, expected) in [
            (Low, utf8, String::new(), vec![]),
            (Low, "", page(meta), vec![]),
            (Low, "text/html", page(meta), vec![]),
            (Low, utf8, page(&format!("{content_type}UTF-8' /><meta charset='UTF-8' />")), vec![]),
            (Low, utf8, page(meta), vec![wrong()]),
            (Low, "text/html; charset = 'UTF-8'", page(meta), vec![wrong()]),
            (Low, utf8, page(&format!("{content_type}ISO-123' />")), vec![differ(&CHARSET_META_TYPE, "the HTTP Header and the META content-type encoding declarations", "UTF-8")]),
            (Low, utf8, page(&format!("{meta}<meta name='CUSTOM_NAME' content='CUSTOM_VALUE'/>")), vec![wrong()]),
            (
                Low,
                utf8,
                page(&format!("{content_type}UTF-8' />{meta}")),
                vec![
                    CHARSET_METAS
                        .hit()
                        .other("There was a charset mismatch between the META charset and the META content-type encoding declaration: [ISO-123] and [UTF-8] do not match."),
                    wrong(),
                ],
            ),
            (Medium, utf8, page(&format!("{content_type}UTF-8' />{meta}")), vec![wrong()]),
            (Low, utf8, xml("UTF-8"), vec![]),
            (Low, "text/xml;charset=UTF-8", xml("utf-8"), vec![]),
            (Low, "text/xml;charset=UTF-8", xml("ISO-123"), vec![differ(&CHARSET_XML, "the HTTP Header and the XML encoding declaration", "UTF-8")]),
            (Low, "image/svg;charset=UTF-8", xml("ISO-123"), vec![differ(&CHARSET_XML, "the HTTP Header and the XML encoding declaration", "UTF-8")]),
            (Low, "text/plain;charset=UTF-8", format!("no {}", xml("ISO-123")), vec![]),
        ] {
            assert_eq!(hits_of(90011, threshold, HTTP, &format!("HTTP/1.1 200 OK\nContent-Type: {kind}\n\n{body}")), expected, "{kind} {body}");
        }
        let nameless = hits_of(90011, Medium, HTTP, "HTTP/1.1 200 OK\nContent-Type: text/xml;charset=UTF-8\n\n<?xml version='1.0'?><zap/>");
        assert!(nameless[0].other.ends_with(": [UTF-8] and [null] do not match."));
    }

    #[test]
    fn a_form_without_a_csrf_token_is_told() {
        let form = |id: &str, more: &str, input: &str| format!(r#"<form id="{id}"{more}><input type="text" {input}/><input type="submit"/></form>"#);
        let post = r#" method="POST""#;
        let without = form("no_csrf_token", post, "");
        let body = |forms: &str| format!("<html><head></head><body>{forms}</body></html>");
        for (page, ids) in [
            ("no html".to_string(), &[][..]),
            (body("<p>no form</p>"), &[]),
            (without.clone(), &[]),
            (body(&without), &["no_csrf_token"]),
            (body(&form("a", post, r#"name="_token""#)), &[]),
            (body(&form("a", post, r#"id="_token""#)), &[]),
            (body(&form("a", post, r#"id="x" name="my_csrfToken_1""#)), &[]),
            (body(&(form("a", post, r#"name="name""#) + &form("b", post, r#"name="csrfToken""#))), &["a"]),
            // One in another, and one that nobody closed.
            (body(r#"<form id="a" method="POST"><form id="b" method="POST"><input name="name"></form><input name="_token"></form>"#), &["b"]),
            (body(r#"<form id="a" method="POST"><input name="name"><form id="b" method="POST"><input name="_token"></form>"#), &["a"]),
            (body(&(form("a", post, r#"name="csrfToken""#) + &form("b", post, r#"name="name""#))), &["b"]),
            (body(&(form("a", post, r#"name="zero""#) + &form("b", post, r#"name="csrfToken""#) + &form("c", post, r#"name="name""#))), &["a", "c"]),
        ] {
            assert_eq!(seen(10202, Medium, HTTP, &page), ids.iter().map(|id| format!(r#"<form id="{id}" method="POST">"#)).collect::<Vec<_>>(), "{page}");
        }
        assert_eq!(hits_of(10202, Medium, HTTP, &format!("HTTP/1.1 200 OK\nContent-Type: application/json\n\n{}", body(&without))), []);
        let four =
            [form("a", "", r#"name="name""#), form("b", post, r#"name="name""#), form("c", r#" method="GET""#, r#"name="name""#), form("d", post, r#"name="csrfToken""#)].concat();
        let hits = hits_of(10202, Medium, HTTP, &html(&body(&four)));
        assert_eq!(
            hits.iter().map(|h| (h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(),
            [(
                r#"<form id="b" method="POST">"#,
                "No known Anti-CSRF token [anticsrf, CSRFToken, __RequestVerificationToken, csrfmiddlewaretoken, authenticity_token, OWASP_CSRFTOKEN, anoncsrf, csrf_token, \
                 _csrf, _csrfSecret, __csrf_magic, CSRF, _token, _csrf_token, _csrfToken, _xsrf] was found in the following HTML form: [Form 2: \"name\" ]."
            )]
        );
        for (ids, listed) in [
            (&["Cat", "car", "Bat", "bar", "art"][..], r#"[Form 1: "art" "bar" "Bat" "car" "Cat" ]"#),
            (&["Id", "username", "Key", "group", "group", "group"], r#"[Form 1: "group" "Id" "Key" "username" ]"#),
        ] {
            let inputs: String = ids.iter().map(|id| format!(r#"<input type="text" id="{id}"/>"#)).collect();
            let hits = hits_of(10202, Medium, HTTP, &html(&body(&format!("<form method=POST>{inputs}</form>"))));
            assert!(hits.len() == 1 && hits[0].other.contains(listed), "{hits:?}");
        }
    }

    #[test]
    fn the_method_of_a_form_and_the_threshold_decide_whether_it_needs_a_csrf_token() {
        for (threshold, get, post) in [(Low, 1, 1), (Medium, 0, 1), (High, 0, 0)] {
            for (method, expected) in [("GET", get), ("get", get), ("gEt", get), ("POST", post), ("post", post), ("pOst", post)] {
                let page = format!("<html><head></head><body><form name=\"someName\" method=\"{method}\" data-no-csrf><input type=\"text\" name=\"name\"/></form></body></html>");
                let hits = hits_of(10202, threshold, "GET http://localhost/ HTTP/1.1", &html(&page));
                assert_eq!(hits.len(), expected, "{threshold:?} {method}");
                assert!(hits.iter().all(|h| h.risk == Severity::Medium));
            }
        }
    }

    #[test]
    fn signs_of_a_modern_application_are_told() {
        let script = r#"<script src="/script.js"></script>"#;
        let noscript = "<noscript>You need to enable JavaScript to run this app.</noscript>";
        for (head, body, evidence) in [
            ("", "<H1>Nothing to see here...</H1>", ""),
            ("", r##"<a href="#">Link</a>"##, r##"<a href="#">Link</a>"##),
            ("", r##"<a href="#blah">Link</a>"##, ""),
            ("", r#"<a href="link" target="_self">Link</a>"#, r#"<a href="link" target="_self">Link</a>"#),
            ("", r#"<a href="">Link</a>"#, r#"<a href="">Link</a>"#),
            ("", "<a>Link</a>", "<a>Link</a>"),
            ("", script, script),
            (script, "", script),
            (script, &format!(r#"<a href="link">link</a>{noscript}"#), noscript),
        ] {
            let expected = if evidence.is_empty() { vec![] } else { vec![evidence] };
            assert_eq!(seen(10109, Medium, HTTPS, &format!("<html><head>{head}</head><body>{body}</body></html>")), expected, "{head} {body}");
        }
        assert_eq!(hits_of(10109, Medium, HTTPS, "HTTP/1.1 200\nContent-Type: application/foo\n\ncontent that would normally raise <a> an alert"), []);
    }

    #[test]
    fn credentials_and_the_question_for_them_in_the_clear_are_told() {
        let run = |scheme: &str, request: &str, response: &str| {
            hits_of(10105, Medium, &format!("POST {scheme}://www.example.com HTTP/1.1\n{request}"), &format!("HTTP/1.1 401 No\n{response}\n"))
        };
        let told = |rest: &str| format!("[POST] [http://www.example.com] uses insecure authentication mechanism {rest}");
        let digest = r#"username="admin", realm="members only""#;
        assert_eq!(run("https", "Authorization: Basic YWRtaW46YWRtaW4=\n", "WWW-Authenticate: Basic\n"), []);
        for (header, expected) in [
            ("Basic YWRtaW46YWRtaW4=".to_string(), Some((Severity::High, "[Basic], revealing username [admin] and password [admin].".to_string()))),
            ("Basic YWRtaW4=".into(), Some((Severity::Medium, "[Basic], revealing username [admin] and password [null].".into()))),
            ("basic *".into(), Some((Severity::Medium, "[basic], revealing username [null] and password [null].".into()))),
            ("Basic a b".into(), None),
            ("Basic".into(), None),
            (format!("Digest {digest}"), Some((Severity::Medium, format!("[Digest], revealing username [admin] and additional information [{digest}].")))),
            ("Digest realm=\"members only\"".into(), None),
            ("Bearer YWRtaW46YWRtaW4=".into(), None),
        ] {
            let expected = expected.map(|(risk, rest)| Hit { risk, ..CREDENTIALS_CAPTURED.hit() }.other(told(&rest)));
            assert_eq!(run("http", &format!("Authorization: {header}\n"), ""), Vec::from_iter(expected), "{header}");
        }
        let asked = run("http", "", "WWW-Authenticate: Basic realm=\"Private\"\nWWW-Authenticate: Negotiate\n");
        assert_eq!(asked, [WEAK_AUTHENTICATION.hit().evidence("www-authenticate: Basic realm=\"Private\"")]);
    }

    #[test]
    fn a_call_of_a_dangerous_function_is_told_once() {
        let (js, page) = ("text/javascript;charset=ISO-8859-1", "text/html;charset=ISO-8859-1");
        for (kind, body, evidence) in [
            (js, "Some text <script>$eval ()</script>\nLine 2\n", "eval ("),
            (js, "Some text <script>eval\t()</script>\nLine 2\n", "eval\t("),
            (js, "Some text <script>eval\n()</script>\nLine 2\n", "eval\n("),
            (js, "Some text <script>eval\r\n()</script>\nLine 2\n", "eval\r\n("),
            (js, "a$eval()", "$eval("),
            (page, "<h1>Some text <script>Some Html Element bypassSecurityTrustHtml()</script></h1>\n<b>No script here</b>\n", "bypassSecurityTrustHtml("),
            (js, "Some text <script>innocentFunction()</script>\nLine 2\n", ""),
            (page, "", ""),
            (page, "<h1>Some text <script>Something innocent happening here</script></h1>\n<b>You should not use bypassSecurityTrustHtml()</b>\n", ""),
            (page, "<h1>Some text <script>Something innocent happening here</script></h1>\n<p><b>Just some words going on</b>\n<script>$eval()</script></p>\n", "eval("),
            (page, "<h1>Some text <script>eval()</script></h1>\n<p><b>Just some words going on</b>\n<script>bypassSecurityTrustHtml()</script></p>\n", "eval("),
            (js, "Some text <script>eval()</script>\nbypassSecurityTrustHtml()\n", "bypassSecurityTrustHtml("),
            (js, "Some text <script>globalEval()</script>\n", ""),
            (js, "Some text <script>parentPromiseValue()</script>\n", ""),
            (js, "Some text <script>var V=hungarian:['A[href*=\"eval.example.org\"]','A[href*=\"ad.example.com \"]'</script>\n", ""),
            (js, "Some text <script>function T(){var n=window,e=navigator;return y([\"ApplePayError\"in n,\"CSSPrimitiveValue\"in</script>\n", ""),
            ("text/plain", "eval()", ""),
        ] {
            let hits = hits_of(10110, Medium, "GET http://example.com/ HTTP/1.1", &format!("HTTP/1.1 200 OK\nContent-Type: {kind}\n\n{body}"));
            let expected = if evidence.is_empty() { vec![] } else { vec![DANGEROUS_FUNCTION.hit().evidence(evidence)] };
            assert_eq!(hits, expected, "{body}");
        }
        assert_eq!(hits_of(10110, Medium, "GET http://example.com/a.js HTTP/1.1", "HTTP/1.1 200 OK\n\n$sce.trustAsHtml(x)").len(), 1);
    }

    #[test]
    fn a_form_without_an_action_is_told_once_at_a_low_threshold() {
        for (body, evidence) in [
            ("", ""),
            ("<form action='ActionMan'>", ""),
            ("<form />", "<form />"),
            ("<form action />", "<form action />"),
            ("<form action='' />", "<form action='' />"),
            ("<form action action='ActionMan' />", "<form action action='ActionMan' />"),
            ("<form /><form />", "<form />"),
        ] {
            let run = |threshold| hits_of(10026, threshold, HTTP, &format!("HTTP/1.1 200\n\n{body}"));
            assert_eq!(run(Low), if evidence.is_empty() { vec![] } else { vec![PARAMETER_OVERRIDE.hit().evidence(evidence)] }, "{body}");
            assert_eq!((run(Medium), run(High)), (vec![], vec![]));
        }
    }

    #[test]
    fn what_follows_a_script_that_closes_itself_is_seen() {
        for elements in [
            &[r#"<script>w('<script src="x"/>', "<b>")</script>"#, "<script src='>'/>", "<i>1</i>", "<script src=a />", "<script>2</script>", "<u>3</u>"][..],
            &["<script src=a />", r#"<script>w('<script src="x"/>')</script>"#, "<i>1</i>"],
            &[r#"<script src=a"b/>"#, "<script>1</script>", r#"<i title="c">1</i>"#],
        ] {
            assert_eq!(exchange(HTTPS, &html(&elements.concat())).html().all().map(whole).collect::<Vec<_>>(), elements);
        }
        let form = "<form action=http://x><script src=a /></form>";
        assert!(hits_of(10042, Medium, HTTPS, &html(form))[0].other.ends_with(form));
    }

    #[test]
    fn a_hostile_page_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        for part in [
            "<form method=post action=https://x/>",
            "<form action=http://x><input id=a>",
            "<script src=//x/a/>",
            "<script src='",
            "<script \"",
            "<script a='/>",
            "<a href=//x rel=opener target=_blank>",
            "<a href=x><noscript>",
            "<link href=//x>",
            "<meta charset=a>",
            "<?xml encoding='",
            "http://polyfill.io/",
            "<script>http://polyfill.io/ eval </script>",
            "<script src=http://polyfill.io/a></script>",
        ] {
            for (scheme, kind) in [("http", "text/html"), ("https", "text/html"), ("http", "text/xml")] {
                let e = exchange(&format!("GET {scheme}://a/ HTTP/1.1"), &format!("HTTP/1.1 200 OK\nContent-Type: {kind};charset=b\n\n<body>{}", part.repeat(10_000)));
                let mut hits = Vec::new();
                RULES.iter().for_each(|rule| (rule.check)(&e, Low, &mut hits));
                assert!(hits.iter().map(|h| h.evidence.len() + h.other.len()).sum::<usize>() < 20_000_000, "{part}");
            }
        }
        assert!(started.elapsed().as_secs() < 60, "{:?}", started.elapsed());
    }
}
