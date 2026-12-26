//! Rules that look for what the user sent where a response should say something of its own: in its cookies, its charset,
//! the attributes of its elements and the address it sends the browser to.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use fancy_regex::Regex;
use url::form_urlencoded;

use super::Rule;
use crate::core::{Bytes, JavaPattern, split_url};
use crate::scanner::{Confidence, Exchange, Hit, Html, Kind, Maturity, Severity, Threshold};
use crate::ui::{Convert, TextCharset};

/// How many parameters of a request count: as many as PHP reads.
const MAX_PARAMS: usize = 1_000;
/// How many times a rule raises something for one page, which can repeat what was sent as often as it likes.
const MAX_HITS: usize = 1_000;
/// How many bytes a hit quotes of anything.
const MAX_QUOTE: usize = 4_096;

pub static RULES: &[Rule] = &[
    Rule { id: 10028, name: REDIRECT.name, maturity: Maturity::Release, check: check_redirect },
    Rule { id: 10029, name: COOKIE.name, maturity: Maturity::Release, check: check_cookies },
    Rule { id: 10030, name: CHARSET.name, maturity: Maturity::Release, check: check_charset },
    Rule { id: 10031, name: ATTRIBUTE.name, maturity: Maturity::Release, check: check_attributes },
    Rule { id: 10043, name: EVENT.name, maturity: Maturity::Release, check: check_events },
];

static REDIRECT: Kind = Kind {
    id: "10028",
    name: "Off-site Redirect",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "Open redirects are one of the OWASP 2010 Top Ten vulnerabilities. This check looks at user-supplied input in query string parameters and POST data to identify where open redirects might be possible. Open redirects occur when an application allows user-supplied input (e.g. https://nottrusted.com) to control an off-site destination. This is generally a pretty accurate way to find where 301 or 302 redirects could be exploited by spammers or phishing attacks.\n\nFor example an attacker could supply a user with the following link: https://example.com/example.php?url=https://malicious.example.com.\n\nNOTE: For the purposes of the passive check the authority portion of the origin and destination were compared. Manual testing may be required to validate the impact of this finding.",
    solution: "To avoid the open redirect vulnerability, parameters of the application script/program must be validated before sending 302 HTTP code (redirect) to the client browser. Implement safe redirect functionality that only redirects to relative URI's, or a list of trusted domains.",
    references: &["https://cheatsheetseries.owasp.org/cheatsheets/Unvalidated_Redirects_and_Forwards_Cheat_Sheet.html", "https://cwe.mitre.org/data/definitions/601.html"],
    cwe: 601,
    wasc: 38,
};

static COOKIE: Kind = Kind {
    id: "10029",
    name: "Cookie Poisoning",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "This check looks at user-supplied input in query string parameters and POST data to identify where cookie parameters might be controlled. This is called a cookie poisoning attack, and becomes exploitable when an attacker can manipulate the cookie in various ways. In some cases this will not be exploitable, however, allowing URL parameters to set cookie values is generally considered a bug.",
    solution: "Do not allow user input to control cookie names and values. If some query string parameters must be set in cookie values, be sure to filter out semicolon's that can serve as name/value pair delimiters.",
    references: &["https://en.wikipedia.org/wiki/HTTP_cookie", "https://cwe.mitre.org/data/definitions/565.html"],
    cwe: 565,
    wasc: 20,
};

static CHARSET: Kind = Kind {
    id: "10030",
    name: "User Controllable Charset",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "This check looks at user-supplied input in query string parameters and POST data to identify where Content-Type or meta tag charset declarations might be user-controlled. Such charset declarations should always be declared by the application. If an attacker can control the response charset, they could manipulate the HTML to perform XSS or other attacks. For example, an attacker controlling the <meta> element charset value is able to declare UTF-7 and is also able to include enough user-controlled payload early in the HTML document to have it interpreted as UTF-7. By encoding their payload with UTF-7 the attacker is able to bypass any server-side XSS protections and embed script in the page.",
    solution: "Force UTF-8 in all charset declarations. If user-input is required to decide a charset declaration, ensure that only an allowed list is used.",
    references: &[],
    cwe: 20,
    wasc: 20,
};

static ATTRIBUTE: Kind = Kind {
    id: "10031",
    name: "User Controllable HTML Element Attribute (Potential XSS)",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "This check looks at user-supplied input in query string parameters and POST data to identify where certain HTML attribute values might be controlled. This provides hot-spot detection for XSS (cross-site scripting) that will require further review by a security analyst to determine exploitability.",
    solution: "Validate all input and sanitize output it before writing to any HTML attributes.",
    references: &["https://cheatsheetseries.owasp.org/cheatsheets/Input_Validation_Cheat_Sheet.html"],
    cwe: 20,
    wasc: 20,
};

static EVENT: Kind = Kind {
    id: "10043",
    name: "User Controllable JavaScript Event (XSS)",
    solution: "Validate all input and sanitize output it before writing to any Javascript on* events.",
    ..ATTRIBUTE
};

const EVENTS: [&str; 38] = [
    "onabort",
    "onbeforeunload",
    "onblur",
    "onchange",
    "onclick",
    "oncontextmenu",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "onerror",
    "onfocus",
    "onhashchange",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onmessage",
    "onmousedown",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onmousewheel",
    "onoffline",
    "ononline",
    "onpopstate",
    "onreset",
    "onresize",
    "onscroll",
    "onselect",
    "onstorage",
    "onsubmit",
    "onunload",
];

/// Something that the user sent.
struct Param {
    name: String,
    value: String,
    /// The value in lower case.
    low: String,
}

/// The parameters of the form and then those of the query, each in order and once, whose value has at least `length`
/// characters.
fn params(e: &Exchange, length: usize) -> Vec<Param> {
    let form = e.request.header("Content-Type").is_some_and(|t| t.to_lowercase().starts_with("application/x-www-form-urlencoded"));
    [if form { e.request.body() } else { &[] }, &Bytes::bytes(&e.request.query())]
        .into_iter()
        .flat_map(|encoded| form_urlencoded::parse(encoded).into_owned().collect::<BTreeSet<_>>())
        .filter(|(_, value)| value.chars().take(length).count() == length)
        .take(MAX_PARAMS)
        .map(|(name, value)| Param { low: value.to_lowercase(), name, value })
        .collect()
}

/// To look the parameters up by their `key`.
fn index(params: &[Param], key: fn(&Param) -> &str) -> HashMap<&str, Vec<&Param>> {
    let mut index: HashMap<_, Vec<_>> = HashMap::new();
    for param in params {
        index.entry(key(param)).or_default().push(param);
    }
    index
}

fn hit(kind: &'static Kind, param: &Param, other: String) -> Hit {
    kind.hit().param(quote(&param.name)).other(other)
}

fn quote(text: &str) -> &str {
    &text[..text.floor_char_boundary(MAX_QUOTE)]
}

/// The text for a GET, that for a POST, and none for another method.
fn by_method(e: &Exchange, get: &'static str, post: &'static str) -> &'static str {
    match e.request.method().to_ascii_uppercase().as_str() {
        "GET" => get,
        "POST" => post,
        _ => "",
    }
}

fn is_html_page(e: &Exchange) -> bool {
    e.has_type(&["text/html", "application/xhtml"])
}

/// The charset that the Content-Type of the response names.
pub(super) fn charset(e: &Exchange) -> Option<String> {
    static CHARSET: LazyLock<Regex> =
        LazyLock::new(|| JavaPattern::compile(r#"charset *= *(?:(?:'([^';\s]+))|(?:"?([^";\s]+)"?))"#, JavaPattern::CASE_INSENSITIVE).expect("static pattern"));
    let named = e.header("Content-Type")?;
    let named = CHARSET.captures(&named).ok()??;
    named.get(2).or(named.get(1)).map(|m| m.as_str().to_string())
}

/// The scheme, the authority and the query of an address. `None` for one that is relative, is not for a server or a
/// file, or has what an address may not have, such as a blank.
fn address(text: &str) -> Option<[&str; 3]> {
    static ADDRESS: LazyLock<regex::Regex> = LazyLock::new(|| {
        let legal = |but: &str| format!(r#"(?:[^\p{{Z}}\p{{Cc}}"<>\\^`{{|}}%#{but}]|%[0-9A-Fa-f]{{2}})*"#);
        let (user, host, path, any) = (legal(r"/?\[\]"), legal(r":/?\[\]"), legal(r"?\[\]"), legal(""));
        let form = format!(r"^((?i)https?|ftp|file)://((?:{user}@)?(?:\[{user}\]|{host})(?::[0-9]*)?)(?:/{path})?(?:\?({any}))?(?:#{any})?$");
        regex::Regex::new(&form).expect("static pattern")
    });
    // Something has to follow the `//`.
    let parts = ADDRESS.captures(text).filter(|parts| parts.get(2).is_some_and(|m| m.start() < text.len()))?;
    Some([1, 2, 3].map(|part| parts.get(part).map_or("", |m| m.as_str())))
}

fn check_redirect(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let Some(location) = e.header("Location").filter(|_| e.is_redirect()) else { return };
    let Some([_, authority, _]) = address(&location) else { return };
    if split_url(e.url()).is_some_and(|(_, own, _)| own.eq_ignore_ascii_case(authority)) {
        return;
    }
    let authority = authority.to_lowercase();
    let intro = by_method(
        e,
        "The 301 or 302 response to a request for the following URL appeared to contain user input in the location header:\n\n",
        "An open redirect controlled by POST parameters was detected. To test if this is a more serious issue, you should try resending that request as a GET, with the POST parameter included as a query string parameter. For example: https://nottrusted.com/page?url=https://lookout.net.\n\nThe 301 or 302 response to a request for the following URL appeared to contain user input in the location header:\n\n",
    );
    for param in params(e, 1).iter().filter(|p| p.low == authority || p.value.contains(&location)) {
        let other = format!("{intro}{}\n\nThe user input found was:\n\n{}={}\n\nThe context was:\n\n{}", quote(e.url()), quote(&param.name), quote(&param.value), quote(&location));
        hits.push(hit(&REDIRECT, param, other));
    }
}

fn check_cookies(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let cookies = e.headers("Set-Cookie");
    if cookies.is_empty() {
        return;
    }
    // A value of one character is in many a cookie by chance.
    let params = params(e, 2);
    let sent = index(&params, |p| &p.value);
    let intro = by_method(
        e,
        "An attacker may be able to poison cookie values through URL parameters. Try injecting a semicolon to see if you can add cookie values (e.g. name=controlledValue;name=anotherValue;).\n\n",
        "An attacker may be able to poison cookie values through POST parameters. To test if this is a more serious issue, you should try resending that request as a GET, with the POST parameter included as a query string parameter. For example: https://nottrusted.com/page?value=maliciousInput.\n\n",
    );
    let charset = charset(e).and_then(|name| TextCharset::for_name(&name)).unwrap_or(TextCharset::Latin1);
    let found = cookies.iter().flat_map(|cookie| {
        let cookie = charset.decode(&Convert::url_decode(&cookie.replace('+', " "), charset));
        // Only a whole part counts, not one that has the value somewhere in it.
        let parts = cookie.split([';', '=', '|']).filter_map(|part| sent.get(part)).flatten();
        let hits = parts.map(|param| {
            let other = format!(
                "{intro}This was identified at:\n\n{}\n\nUser-input was found in the following cookie:\n{}\n\nThe user input was:\n{}={}",
                quote(e.url()),
                quote(&cookie),
                quote(&param.name),
                quote(&param.value)
            );
            hit(&COOKIE, param, other)
        });
        hits.take(MAX_HITS).collect::<Vec<_>>()
    });
    hits.extend(found.take(MAX_HITS));
}

fn check_charset(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if e.status() != 200 {
        return;
    }
    let params = params(e, 0);
    if params.is_empty() {
        return;
    }
    // Each charset that is declared, with the tag and the attribute that do.
    let mut declared: Vec<(&str, &str, String)> = Vec::new();
    if is_html_page(e) {
        for meta in e.html().elements("meta").filter(|m| m.attr("http-equiv").is_some_and(|v| v.eq_ignore_ascii_case("content-type"))) {
            if let Some((_, charset)) = Bytes::trim(&meta.attr("content").unwrap_or_default()).split_once("charset=") {
                declared.push(("META", "Content-Type", charset.to_string()));
            }
        }
    } else if e.body().strip_prefix("<?xml").is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace()))
        || e.html().doctypes().next().is_some_and(|d| d.to_lowercase().contains("xhtml"))
    {
        declared.extend(xml_encoding(e.body()).map(|charset| (r"\?xml", "encoding", charset)));
    } else {
        return;
    }
    declared.extend(charset(e).map(|charset| ("Content-Type HTTP header", "charset", charset)));
    let found = declared.iter().flat_map(|(tag, attribute, charset)| {
        params.iter().filter(|p| p.value.eq_ignore_ascii_case(charset)).map(move |param| {
            let (name, value, charset) = (quote(&param.name), quote(&param.value), quote(charset));
            let other = format!("A(n) [{tag}] tag [{attribute}] attribute\n\nThe user input found was:\n{name}={value}\n\nThe charset value it controlled was:\n{charset}");
            hit(&CHARSET, param, other)
        })
    });
    hits.extend(found.take(MAX_HITS));
}

/// What the first XML declaration says, if it says anything.
fn xml_encoding(text: &str) -> Option<String> {
    let (_, declaration) = text.split_once("<?xml")?;
    let (declaration, _) = declaration.split_once("?>")?;
    let tag = Html::new(format!("<xml{declaration}>"));
    let encoding = tag.elements("xml").next()?.attr("encoding");
    encoding.filter(|encoding| !encoding.is_empty())
}

fn check_attributes(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if e.status() != 200 || !is_html_page(e) {
        return;
    }
    let params = params(e, 2);
    if params.is_empty() {
        return;
    }
    let found = e.html().all().flat_map(|element| {
        let params = &params;
        element.attrs().flat_map(move |(name, value)| {
            let (value, controlling) = controlling(element.name(), name, &value, params);
            controlling.into_iter().map(move |param| {
                let other = format!(
                    "User-controlled HTML attribute values were found. Try injecting special characters to see if XSS might be possible. The page at the following URL:\n\n{}\n\nappears to include user input in:\na(n) [{}] tag [{}] attribute\n\nThe user input found was:\n{}={}\n\nThe user-controlled value was:\n{}",
                    quote(e.url()),
                    quote(element.name()),
                    quote(name),
                    quote(&param.name),
                    quote(&param.value),
                    quote(&value)
                );
                hit(&ATTRIBUTE, param, other)
            })
        })
    });
    hits.extend(found.take(MAX_HITS));
}

/// The parameters that decide how the value of an attribute starts or, if it is an address, one of its parts, and the
/// value as it was compared.
fn controlling<'p>(element: &str, name: &str, value: &str, params: &'p [Param]) -> (String, Vec<&'p Param>) {
    static REFRESH: LazyLock<Regex> = LazyLock::new(|| JavaPattern::compile(r"^\s*[0-9]+\s*;\s*url\s*=(.*)\z", 0).expect("static pattern"));
    let mut value = value.to_lowercase();
    let is_content = element == "meta" && name == "content";
    if is_content && let Ok(Some(refresh)) = REFRESH.captures(&value) {
        value = Bytes::trim(&refresh[1]).to_string();
    }
    let is_address = value.find("://").is_some_and(|at| at > 0);
    let Some([scheme, authority, query]) = (if is_address { address(&value) } else { Some([""; 3]) }) else { return (value, Vec::new()) };
    let query = query.find('/').filter(|at| *at > 0).map_or(query, |at| &query[..at]);
    // The charset has a rule of its own.
    if is_content && value.contains("charset") {
        return (value, Vec::new());
    }
    let parts: HashSet<&str> = if is_content { value.split([';', '=', ',']).map(Bytes::trim).collect() } else { HashSet::new() };
    let mut controlling = Vec::new();
    for param in params {
        let low = param.low.as_str();
        // To look up a value takes time by its length, which may be far more than that of the attribute.
        let is_part = low.len() <= value.len() && parts.contains(low);
        if is_part || value.starts_with(low) || [scheme, authority, query].contains(&low) || (is_address && low.starts_with(&value)) {
            controlling.push(param);
        }
        if is_part {
            break;
        }
    }
    (value, controlling)
}

fn check_events(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if e.status() != 200 || !is_html_page(e) {
        return;
    }
    let params = params(e, 1);
    if params.is_empty() {
        return;
    }
    let sent = index(&params, |p| &p.low);
    let events = e.html().all().flat_map(|element| element.attrs()).filter(|(name, _)| EVENTS.contains(name));
    let found = events.flat_map(|(name, value)| {
        let low = value.to_lowercase();
        let parts = low.split([';', '=', ',', ':']).filter_map(|part| sent.get(part)).flatten();
        let hits = parts.map(|param| {
            let other = format!(
                "User-controlled javascript event(s) was found. Exploitability will need to be manually determined. The page at the following URL:\n\n{}\n\nincludes the following Javascript event which may be attacker-controllable:\n\nUser-input was found in the following data of an [{name}] event:\n{}\n\nThe user input was:\n{}",
                quote(e.url()),
                quote(&value),
                quote(&param.value)
            );
            hit(&EVENT, param, other)
        });
        hits.take(MAX_HITS).collect::<Vec<_>>()
    });
    hits.extend(found.take(MAX_HITS));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing;

    const PAGE: &str = "HTTP/1.1 200 OK\nContent-Type: text/html\n\n";

    fn hits(id: u32, request: &str, response: &str) -> Vec<Hit> {
        testing::hits(RULES.iter().find(|r| r.id == id).unwrap(), request, response)
    }

    /// The names of the parameters that rule `id` raises for each request, the query of a GET or a whole one, and response.
    fn check(id: u32, table: &[(&str, &str, &[&str])]) {
        for (request, response, expected) in table {
            let request = if request.contains(' ') { request.to_string() } else { format!("GET http://example.com/i.php{request} HTTP/1.1") };
            let raised = hits(id, &request, response);
            assert_eq!(raised.iter().map(|h| h.param.as_str()).collect::<Vec<_>>(), *expected, "{request} {response}");
        }
    }

    fn page(body: &str) -> String {
        format!("{PAGE}{body}")
    }

    fn post(target: &str) -> String {
        format!("POST {target} HTTP/1.1\nContent-Type: application/x-www-form-urlencoded\n\nname=jane")
    }

    #[test]
    fn a_redirect_to_an_address_that_was_sent_is_raised() {
        let to = |status: u32, location: &str| format!("HTTP/1.1 {status} Moved\nLocation: {location}\n\n");
        for status in [300, 301, 302, 303, 307, 308] {
            check(10028, &[("?place=http://evil.com", &to(status, "http://evil.com"), &["place"])]);
        }
        check(
            10028,
            &[
                ("", "HTTP/1.1 200 OK\n\n", &[]),
                ("", "HTTP/1.1 301 Moved\n\n", &[]),
                ("?place=http://evil.com", &to(301, ""), &[]),
                ("", &to(301, "http://evil.com"), &[]),
                ("?place=", &to(301, "http://evil.com"), &[]),
                ("?place=fred", &to(301, "http://evil.com"), &[]),
                (&post("http://example.com/i.php?place=evil.com"), &to(302, "http://evil.com"), &["place"]),
                (&post("http://evil.com/i.php?place=evil.com"), &to(302, "http://evil.com"), &[]),
                ("?place=http://example.com", &to(301, "http://example.com"), &[]),
                ("?place=http", &to(301, "http://evil.com/xyz"), &[]),
                ("?place=/images", &to(301, "/images"), &[]),
                // The place it goes to, whatever else is in the address, but not one that is no address.
                ("?b=EVIL.com:81&a=x&c=evil.com", &to(301, "HTTPS://evil.com:81/?x=y"), &["b"]),
                ("?place=evil.com", &to(301, "http://evil.com/a b"), &[]),
                ("?place=evil.com", &to(301, "/go?to=http://evil.com"), &[]),
                ("?place=evil.com", &to(200, "http://evil.com"), &[]),
            ],
        );
        let raised = hits(10028, "GET http://example.com/?a=evil.com HTTP/1.1", &to(302, "http://evil.com/x"));
        assert_eq!(
            raised[0].other,
            "The 301 or 302 response to a request for the following URL appeared to contain user input in the location header:\n\nhttp://example.com/?a=evil.com\n\nThe user input found was:\n\na=evil.com\n\nThe context was:\n\nhttp://evil.com/x"
        );
    }

    #[test]
    fn a_cookie_with_a_value_that_was_sent_is_raised() {
        let set = |cookie: &str| format!("HTTP/1.1 200 OK\nContent-Type: text/html\nSet-Cookie: {cookie}\n\n");
        check(
            10029,
            &[
                ("", PAGE, &[]),
                ("", &set("Set-Cookie: aCookie=aValue; Secure"), &[]),
                ("?place=&name=", &set("Set-Cookie: aCookie=aValue; Secure"), &[]),
                ("?place=&name=fred", &set("Set-Cookie: aCookie=\"\"; Secure"), &[]),
                ("?place=&name=fred", &set(""), &[]),
                ("?place=&name=fred", &set("Set-Cookie: aCookie=fred; Secure"), &["name"]),
                ("?place=&name=fred", &set("Set-Cookie: aCookie=freddy; Secure"), &[]),
                (&post("http://example.com/i.php?place=evil"), "HTTP/1.1 302 Found\nSet-Cookie: Set-Cookie: aCookie=evil; Secure\n\n", &["place"]),
                // One character is not enough, and case counts.
                ("?a=1&b=Fred", &set("x=1|fred"), &[]),
                ("?a=a+b&b=%C3%A9%C3%A9", "HTTP/1.1 200 OK\nContent-Type: a/b; charset='utf-8'\nSet-Cookie: x=a%20b|a+b|%c3%a9%C3%A9|100%\n\n", &["a", "a", "b"]),
                (&post("http://example.com/?z=jane&a=jane"), &set("x=jane"), &["name", "a", "z"]),
            ],
        );
        let raised = hits(10029, "GET http://example.com/?a=evil HTTP/1.1", &set("x=evil%3B"));
        assert_eq!(
            raised[0].other,
            "An attacker may be able to poison cookie values through URL parameters. Try injecting a semicolon to see if you can add cookie values (e.g. name=controlledValue;name=anotherValue;).\n\nThis was identified at:\n\nhttp://example.com/?a=evil\n\nUser-input was found in the following cookie:\nx=evil;\n\nThe user input was:\na=evil"
        );
    }

    #[test]
    fn a_charset_that_was_sent_is_raised() {
        let typed = |content_type: &str, body: &str| format!("HTTP/1.1 200 OK\nContent-Type: {content_type}\n\n{body}");
        let meta = |charset: &str| page(&format!("<html><META http-equiv=\"Content-Type\" content=\"text/html; charset={charset}\"></html>"));
        check(
            10030,
            &[
                ("", "HTTP/1.1 406 No\nContent-Type: text/html\n\n", &[]),
                ("?cs=utf-8", "HTTP/1.1 406 No\nContent-Type: text/html; charset=utf-8\n\n", &[]),
                ("", PAGE, &[]),
                ("?cs=utf-8", &typed("application/json; charset=utf-8", ""), &[]),
                ("?place=&name=", PAGE, &[]),
                ("?cs=utf-8", &typed("text/html; charset=", ""), &[]),
                ("?cs=utf-8", &typed("text/html; charset=utf-8", ""), &["cs"]),
                ("?cs=utf-8", &meta(""), &[]),
                ("?cs=utf-8", &page("<html><META http-equiv=\"info\" content=\"Someinfo\"></html>"), &[]),
                ("?cs=utf-8", &meta("utf-8"), &["cs"]),
                ("?cs=utf-8", &typed("text/xml", "<?xml version='1.0' encoding=?>"), &[]),
                ("?cs=utf-8", &typed("text/xml", "<?xml version='1.0' encoding='utf-8'?>"), &["cs"]),
                ("?cs=UTF-8", &typed("text/xml; charset=\"utf-8\"", "<?xml version='1.0' encoding='utf-8'?>"), &["cs", "cs"]),
                ("?cs=utf-8", &typed("text/xml", "<!DOCTYPE html PUBLIC '-//W3C//DTD XHTML 1.0'><?xml encoding=\"utf-8\"?>"), &["cs"]),
                ("?cs=utf-8", &typed("text/xml; charset=utf-8", "<a/>"), &[]),
                ("?cs=utf-8", &typed("text/xml; charset=utf-8", "<?xml-stylesheet href='a'?><a/>"), &[]),
            ],
        );
        let raised = hits(10030, "GET http://example.com/?a=UTF-8 HTTP/1.1", &meta("utf-8"));
        assert_eq!(raised[0].other, "A(n) [META] tag [Content-Type] attribute\n\nThe user input found was:\na=UTF-8\n\nThe charset value it controlled was:\nutf-8");
    }

    #[test]
    fn an_attribute_that_starts_with_what_was_sent_is_raised() {
        const TWO: &str = "?place=here&name=fred";
        let refresh = page("<html><meta http-equiv=\"refresh\" content=\"0; url=http://example.com/\"></html>");
        let link = |to: &str| page(&format!("<a href=\"{to}\">"));
        check(
            10031,
            &[
                ("?name=fred", "HTTP/1.1 406 No\nContent-Type: text/html\n\n<a b=fred>", &[]),
                ("?name=fred", "HTTP/1.1 200 OK\nContent-Type: application/json\n\n<a b=fred>", &[]),
                ("?name=fred", "HTTP/1.1 200 OK\n\n<a b=fred>", &[]),
                ("", &page("<a b=fred>"), &[]),
                ("?place=&name=", &page("<a b=fred c='' d>"), &[]),
                (TWO, &page("<html><H1>Title</H1></html>"), &[]),
                (TWO, &page("<html><img src=\"x.jpg\" alt=\"Some image (x)\")></img></html>"), &[]),
                (TWO, &page("<html><meta name=\"description\" content=\"UnitTest Content\"></html>"), &[]),
                (TWO, &page("<html><meta name=\"description\" content=\"fred\"></html>"), &["name"]),
                (TWO, &refresh, &[]),
                ("?place=http://example.com/", &refresh, &["place"]),
                ("?step=1", &page("<html><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"></html>"), &[]),
                ("?flag=y", &page("<html><meta name=\"apple-mobile-web-app-capable\" content=\"yes\"></html>"), &[]),
                (
                    "?place=http://example.com/&name=fred",
                    &page("<html><meta http-equiv=\"refresh\" content=\"0; url=http://example.com/\"><img src=\"x.jpg\" alt=fred></img></html>"),
                    &["place", "name"],
                ),
                (TWO, &page("<html><img src=\"x.jpg\" alt=\"fred, here\")></img></html>"), &["name"]),
                // One part of a meta tag is enough, and its charset is not for this rule.
                ("?a=noindex&b=nofollow", &page("<meta name=robots content='x, NOFOLLOW, noindex'>"), &["a"]),
                ("?a=text/html&b=utf-8", &page("<meta content='text/html; charset=utf-8'>"), &[]),
                // The parts of an address, but not of one that is relative or broken.
                ("?a=https&b=evil.com:8&c=x=y&d=evil", &link("HTTPS://evil.com:8/p?x=y/z#f"), &["a", "b", "c"]),
                ("?a=http://evil.com/and/more", &link("http://evil.com"), &["a"]),
                ("?a=%2Fgo", &link("/go?to=http://evil.com"), &[]),
                ("?a=evil.com", &link("http://evil.com/a b"), &[]),
                ("?a=evil.com", &link("http://evil.com:x/"), &[]),
            ],
        );
        let raised = hits(10031, "GET http://example.com/?a=Fred HTTP/1.1", &page("<IMG alt='FREDDY'>"));
        assert_eq!(
            raised[0].other,
            "User-controlled HTML attribute values were found. Try injecting special characters to see if XSS might be possible. The page at the following URL:\n\nhttp://example.com/?a=Fred\n\nappears to include user input in:\na(n) [img] tag [alt] attribute\n\nThe user input found was:\na=Fred\n\nThe user-controlled value was:\nfreddy"
        );
    }

    #[test]
    fn an_event_with_what_was_sent_is_raised() {
        const TWO: &str = "?place=here&name=fred";
        check(
            10043,
            &[
                ("?name=fred", "HTTP/1.1 406 No\nContent-Type: text/html\n\n<a onclick=fred>", &[]),
                ("?name=fred", "HTTP/1.1 200 OK\nContent-Type: application/json\n\n<a onclick=fred>", &[]),
                ("?name=fred", "HTTP/1.1 200 OK\n\n<a onclick=fred>", &[]),
                ("", &page("<a onclick=fred>"), &[]),
                ("?place=&name=", &page("<a onclick='' onload>"), &[]),
                (TWO, &page("<html><img src=\"x.jpg\" onerror=alert(\"Error\")></img></html>"), &[]),
                (TWO, &page("<html><img src=\"x.jpg\" onblah=fred></img></html>"), &[]),
                (TWO, &page("<html><img src=\"x.jpg\" onerror=fred></img></html>"), &["name"]),
                (TWO, &page("<p ONCLICK='a=FRED;b:here,freddy'>"), &["name", "place"]),
            ],
        );
        let raised = hits(10043, "GET http://example.com/?a=fred HTTP/1.1", &page("<p onclick='x=Fred'>"));
        assert_eq!(
            raised[0].other,
            "User-controlled javascript event(s) was found. Exploitability will need to be manually determined. The page at the following URL:\n\nhttp://example.com/?a=fred\n\nincludes the following Javascript event which may be attacker-controllable:\n\nUser-input was found in the following data of an [onclick] event:\nx=Fred\n\nThe user input was:\nfred"
        );
    }

    #[test]
    fn an_address_has_only_what_it_may() {
        for (text, expected) in [
            ("http://example.com/", Some(["http", "example.com", ""])),
            ("http://user@example.com:80/a?b=c/d#e", Some(["http", "user@example.com:80", "b=c/d"])),
            ("file:///etc/passwd", Some(["file", "", ""])),
            ("http://a/?b[c]=1", Some(["http", "a", "b[c]=1"])),
            ("http://a.com?x=1/2", Some(["http", "a.com", "x=1/2"])),
            ("http://[::1]:80/%41", Some(["http", "[::1]:80", ""])),
            ("http://\u{e9}x_y.com/\u{e9}", Some(["http", "\u{e9}x_y.com", ""])),
            ("http://a@b@c/x", Some(["http", "a@b@c", ""])),
        ] {
            assert_eq!(address(text), expected, "{text}");
        }
        for text in
            ["http://a:b/", "http://a:1:2/", "http://[::1/", "http://a/b c", "http://a/b|c", "http://a/b[c", "http://a/#b#c", "http://a/%zz", "http://a/%4", "http://a.com\\x"]
        {
            assert_eq!(address(text), None, "{text}");
        }
        for text in ["http://", "javascript:x('http://a')", "/r?u=http://x", "ws://a.com/x", "a b://x", "http://a.com\"x", "http://a/\u{a0}", "http://a/\n"] {
            assert_eq!(address(text), None, "{text}");
        }
    }

    #[test]
    fn a_hostile_exchange_takes_no_longer_than_another() {
        let started = std::time::Instant::now();
        let query: String = (0..50_000).map(|i| format!("p{i}=aa&")).collect();
        let request = format!("GET http://example.com/?a={}&{query} HTTP/1.1", "http://a/".repeat(100_000));
        for (sent, expected) in [("aa", [0, MAX_HITS, 0, MAX_HITS, MAX_HITS]), ("bb", [0; 5])] {
            let body = format!("<meta content={sent};{sent}><a b=http://{sent}/ onclick={sent};{sent}>").repeat(5_000);
            let response = format!("HTTP/1.1 200 OK\nContent-Type: text/html\nSet-Cookie: {}\n\n{body}", format!("{sent};").repeat(50_000));
            let raised: Vec<usize> = RULES.iter().map(|rule| testing::hits(rule, &request, &response).len()).collect();
            assert_eq!(raised, expected);
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
}
