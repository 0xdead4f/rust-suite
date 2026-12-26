//! What caches may keep of the responses, and what came from one.

use chrono::{DateTime, NaiveDateTime};

use crate::scanner::{Confidence, Exchange, Hit, Kind, Severity, Threshold};

static CACHE_CONTROL: Kind = Kind {
    id: "10015",
    name: "Re-examine Cache-control Directives",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "The cache-control header has not been set properly or is missing, allowing the browser and proxies to cache content. For static assets like css, js, or image files this might be intended, however, the resources should be reviewed to ensure that no sensitive content will be cached.",
    solution: "For secure content, ensure the cache-control HTTP header is set with \"no-cache, no-store, must-revalidate\". If an asset should be cached consider setting the directives \"public, max-age, immutable\".",
    references: &[
        "https://cheatsheetseries.owasp.org/cheatsheets/Session_Management_Cheat_Sheet.html#web-content-caching",
        "https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Cache-Control",
        "https://grayduck.mn/2021/09/13/cache-control-recommendations/",
    ],
    cwe: 525,
    wasc: 13,
};

static CACHE_HIT: Kind = Kind {
    id: "10050-1",
    name: "Retrieved from Cache",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "The content was retrieved from a shared cache. If the response data is sensitive, personal or user-specific, this may result in sensitive information being leaked. In some cases, this may even result in a user gaining complete control of the session of another user, depending on the configuration of the caching components in use in their environment. This is primarily an issue where caching servers such as \"proxy\" caches are configured on the local network. This configuration is typically found in corporate or educational environments, for instance.",
    solution: DO_NOT_CACHE,
    references: &["https://datatracker.ietf.org/doc/html/rfc7234", "https://datatracker.ietf.org/doc/html/rfc7231", "https://www.rfc-editor.org/rfc/rfc9110.html"],
    cwe: 525,
    wasc: 0,
};
static AGED: Kind = Kind { id: "10050-2", ..CACHE_HIT };

const DO_NOT_CACHE: &str = "Validate that the response does not contain sensitive, personal or user-specific information. If it does, consider the use of the following HTTP response headers, to limit, or prevent the content being stored and retrieved from the cache by another user:\nCache-Control: no-cache, no-store, must-revalidate, private\nPragma: no-cache\nExpires: 0\nThis configuration directs both HTTP 1.0 and HTTP 1.1 compliant caching servers to not store the response, and to not retrieve the response (without validation) from the cache, in response to a similar request.";

static NON_STORABLE: Kind = Kind {
    id: "10049-1",
    name: "Non-Storable Content",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "The response contents are not storable by caching components such as proxy servers. If the response does not contain sensitive, personal or user-specific information, it may benefit from being stored and cached, to improve performance.",
    solution: "The content may be marked as storable by ensuring that the following conditions are satisfied:\nThe request method must be understood by the cache and defined as being cacheable (\"GET\", \"HEAD\", and \"POST\" are currently defined as cacheable)\nThe response status code must be understood by the cache (one of the 1XX, 2XX, 3XX, 4XX, or 5XX response classes are generally understood)\nThe \"no-store\" cache directive must not appear in the request or response header fields\nFor caching by \"shared\" caches such as \"proxy\" caches, the \"private\" response directive must not appear in the response\nFor caching by \"shared\" caches such as \"proxy\" caches, the \"Authorization\" header field must not appear in the request, unless the response explicitly allows it (using one of the \"must-revalidate\", \"public\", or \"s-maxage\" Cache-Control response directives)\nIn addition to the conditions above, at least one of the following conditions must also be satisfied by the response:\nIt must contain an \"Expires\" header field\nIt must contain a \"max-age\" response directive\nFor \"shared\" caches such as \"proxy\" caches, it must contain a \"s-maxage\" response directive\nIt must contain a \"Cache Control Extension\" that allows it to be cached\nIt must have a status code that is defined as cacheable by default (200, 203, 204, 206, 300, 301, 404, 405, 410, 414, 501).",
    references: &["https://datatracker.ietf.org/doc/html/rfc7234", "https://datatracker.ietf.org/doc/html/rfc7231", "https://www.w3.org/Protocols/rfc2616/rfc2616-sec13.html"],
    cwe: 524,
    wasc: 13,
};
static STORABLE: Kind = Kind {
    id: "10049-2",
    name: "Storable but Non-Cacheable Content",
    description: "The response contents are storable by caching components such as proxy servers, but will not be retrieved directly from the cache, without validating the request upstream, in response to similar requests from other users.",
    solution: "",
    ..NON_STORABLE
};
static CACHEABLE: Kind = Kind {
    id: "10049-3",
    name: "Storable and Cacheable Content",
    description: "The response contents are storable by caching components such as proxy servers, and may be retrieved directly from the cache, rather than from the origin server by the caching servers, in response to similar requests from other users. If the response data is sensitive, personal or user-specific, this may result in sensitive information being leaked. In some cases, this may even result in a user gaining complete control of the session of another user, depending on the configuration of the caching components in use in their environment. This is primarily an issue where \"shared\" caching servers such as \"proxy\" caches are configured on the local network. This configuration is typically found in corporate or educational environments, for instance.",
    solution: DO_NOT_CACHE,
    ..NON_STORABLE
};

pub fn cache_control(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_https() || e.response.body().is_empty() || e.request.method() == "POST" || e.is_image() {
        return;
    }
    let exempt = e.status() >= 300 || !e.is_text() || e.is_javascript() || e.is_css();
    if threshold != Threshold::Low && exempt {
        return;
    }
    let control = e.headers("Cache-Control").join(", ").to_lowercase();
    if !["no-store", "no-cache", "must-revalidate"].iter().all(|d| control.contains(d)) {
        hits.push(CACHE_CONTROL.hit().param("cache-control").evidence(control));
    }
}

pub fn from_cache(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let proxies = e.headers("X-Cache");
    let mut proxies = proxies.iter().flat_map(|h| h.split(',')).map(|p| p.strip_prefix(' ').unwrap_or(p));
    // A cache that keeps to HTTP/1.1 tells the age of what it had.
    if let Some(proxy) = proxies.find(|p| p.split(' ').next().is_some_and(|word| word.eq_ignore_ascii_case("HIT"))) {
        hits.push(CACHE_HIT.hit().evidence(proxy));
    } else if let Some(age) = e.headers("Age").iter().find(|a| a.parse::<i64>().is_ok_and(|a| a >= 0)) {
        hits.push(AGED.hit().evidence(format!("Age: {age}")).other("The presence of the 'Age' header indicates that a HTTP/1.1 compliant caching server is in use."));
    }
}

/// Whether a shared cache may keep the response, and give it to others without asking the site, by RFC 7234.
pub fn cacheable(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    hits.extend(storability(e));
}

/// The status codes that let a cache keep a response which says nothing about it.
const KEPT: [i32; 11] = [200, 203, 204, 206, 300, 301, 404, 405, 410, 414, 501];
const YEAR: i64 = 365 * 24 * 60 * 60;

fn storability(e: &Exchange) -> Option<Hit> {
    let refused = |evidence: String| Some(NON_STORABLE.hit().evidence(evidence));
    let method = e.request.method();
    if !["GET", "HEAD", "POST"].iter().any(|m| method.eq_ignore_ascii_case(m)) {
        return refused(method + " ");
    }
    let status = e.status();
    if !(100..600).contains(&status) {
        return refused(status.to_string());
    }
    let control = e.headers("Cache-Control");
    let all = [e.request.headers("Pragma"), e.headers("Pragma"), e.request.headers("Cache-Control"), control.clone()].concat();
    if let Some(directive) = find(&all, &["no-store"]).or_else(|| find(&control, &["private"])) {
        return refused(directive.into());
    }
    if e.request.header("Authorization").is_some() && find(&control, &["must-revalidate", "public", "s-maxage="]).is_none() {
        return refused("authorization:".into());
    }
    let expires = e.headers("Expires");
    if expires.is_empty() && !KEPT.contains(&status) && find(&control, &["max-age=", "s-maxage=", "public"]).is_none() {
        // All else is missing, so the status is what there is to show.
        return refused(status.to_string());
    }
    if let Some(directive) = find(&control, &["no-cache"]) {
        return Some(STORABLE.hit().evidence(directive));
    }

    let shared: Vec<&str> = control.iter().flat_map(|h| directives(h)).filter(|d| is(d, &["s-maxage="])).collect();
    // One that is no number is not judged at all.
    let shared_ages = shared.iter().map(|d| age(d)).collect::<Option<Vec<i64>>>()?;
    let fresh = match (shared_ages.as_slice(), shared.as_slice()) {
        ([age], [directive]) => Some((*age, *directive)),
        _ => max_age(&control).or_else(|| until_expiry(&expires, &e.headers("Date"))),
    };
    let (lifetime, evidence, other) = match fresh {
        Some((lifetime, evidence)) => (lifetime, evidence, ""),
        None => (
            YEAR,
            "",
            "In the absence of an explicitly specified caching lifetime directive in the response, a liberal lifetime heuristic of 1 year was assumed. This is permitted by rfc7234.",
        ),
    };
    if lifetime > 0 {
        return Some(CACHEABLE.hit().evidence(evidence).other(other));
    }
    let blocked = control.iter().rev().find_map(|h| directives(h).find(|d| is(d, &["must-revalidate", "proxy-revalidate", "s-maxage=", "max-age="])));
    Some(match blocked {
        Some(directive) => STORABLE.hit().evidence(directive),
        None => CACHEABLE.hit().other("The response is stale, and stale responses are not configured to be re-validated or blocked, using the 'must-revalidate', 'proxy-revalidate', 's-maxage', or 'max-age' response 'Cache-Control' directives."),
    })
}

/// The directives of a header. Only spaces part them, so that several with nothing but commas between them are one.
fn directives(header: &str) -> impl Iterator<Item = &str> {
    header.split(' ').map(|d| d.strip_suffix(',').unwrap_or(d))
}

/// Whether `directive` is one of `names`, or starts with one that ends in `=`.
fn is(directive: &str, names: &[&str]) -> bool {
    let directive = directive.to_ascii_lowercase();
    names.iter().any(|name| if name.ends_with('=') { directive.starts_with(name) } else { directive == *name })
}

fn find<'a>(headers: &'a [String], names: &[&str]) -> Option<&'a str> {
    headers.iter().flat_map(|h| directives(h)).find(|d| is(d, names))
}

/// The number after the `=`, up to a comma.
fn age(directive: &str) -> Option<i64> {
    directive.split_once('=')?.1.split(',').next()?.parse().ok()
}

/// The `max-age`, if there is just one that is a number and none after it that is not.
fn max_age(control: &[String]) -> Option<(i64, &str)> {
    let all: Vec<_> = control.iter().flat_map(|h| h.split([' ', ','])).filter(|d| is(d, &["max-age="])).map(|d| (age(d), d)).collect();
    let (last, directive) = *all.last()?;
    let one = all.iter().filter(|(age, _)| age.is_some()).count() == 1;
    last.filter(|_| one).map(|age| (age, directive))
}

/// The seconds from the only `Date` to the only `Expires`; none are left when the latter is no date.
fn until_expiry<'a>(expires: &'a [String], dates: &[String]) -> Option<(i64, &'a str)> {
    let ([expires], [date]) = (expires, dates) else { return None };
    let Some(end) = timestamp(expires) else { return Some((0, expires)) };
    Some((end.saturating_sub(timestamp(date)?), expires))
}

/// Of a date in any of the forms that HTTP has had, in seconds.
fn timestamp(date: &str) -> Option<i64> {
    if let Ok(date) = DateTime::parse_from_rfc2822(date) {
        return Some(date.timestamp());
    }
    let zoned = date.strip_suffix(" GMT").or_else(|| date.strip_suffix(" UTC"));
    // A year of two digits goes first: as one of four it would be in the first century.
    let forms = [(zoned, "%A, %d-%b-%y %H:%M:%S"), (zoned, "%A, %d-%b-%Y %H:%M:%S"), (Some(date), "%a %b %e %H:%M:%S %Y")];
    forms.iter().find_map(|(date, form)| NaiveDateTime::parse_from_str((*date)?, form).ok()).map(|date| date.and_utc().timestamp())
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{hits, hits_at};
    use super::super::RULES;
    use super::*;
    use crate::scanner::passive::Rule;

    fn rule(id: u32) -> &'static Rule {
        RULES.iter().find(|r| r.id == id).unwrap()
    }

    #[test]
    fn a_page_that_caches_may_keep_is_told() {
        use Threshold::{High, Low, Medium};
        const HTML: &str = "text/html;charset=ISO-8859-1";
        const PAGE: &str = "GET https://www.example.com/test/";
        let all = [Low, Medium, High];
        /// The thresholds, the request, the status, the type, the other headers and the evidence.
        type Case<'a> = (&'a [Threshold], &'a str, &'a str, &'a str, &'a str, Option<&'a str>);
        let cases: [Case; 18] = [
            (&all, "GET http://www.example.com/test/", "200 OK", HTML, "", None),
            (&all, "POST https://www.example.com/test/", "200 OK", HTML, "", None),
            (&all, "GET https://www.example.com/a.png", "200 OK", HTML, "", None),
            (&all, PAGE, "200 OK", HTML, "", Some("")),
            (&all, PAGE, "200 OK", HTML, "Cache-Control: no-cache, no-store, must-revalidate\n", None),
            (&all, PAGE, "200 OK", HTML, "Cache-Control: no-cache\nCache-Control: No-Store, must-revalidate\n", None),
            (&all, PAGE, "200 OK", HTML, "Cache-Control: no-store, must-revalidate\n", Some("no-store, must-revalidate")),
            (&all, PAGE, "200 OK", HTML, "Cache-Control: no-cache, must-revalidate\n", Some("no-cache, must-revalidate")),
            (&all, PAGE, "200 OK", HTML, "Cache-Control: no-store, no-cache\n", Some("no-store, no-cache")),
            (&[Low], PAGE, "301 Moved Permanently", HTML, "Location: http://www.example.org/test2\n", Some("")),
            (&[Medium, High], PAGE, "301 Moved Permanently", HTML, "Location: http://www.example.org/test2\n", None),
            (&[Low], PAGE, "401 Unauthorized", HTML, "", Some("")),
            (&[Medium, High], PAGE, "401 Unauthorized", HTML, "", None),
            (&[Medium, High], PAGE, "999 Denied", HTML, "", None),
            (&[Low], "GET https://www.example.com/test.js", "200 OK", "text/javascript;charset=ISO-8859-1", "", Some("")),
            (&[Medium, High], "GET https://www.example.com/test.js", "200 OK", "text/javascript;charset=ISO-8859-1", "", None),
            (&[Low], "GET https://www.example.com/test.css", "200 OK", "text/css;charset=ISO-8859-1", "", Some("")),
            (&[Medium, High], "GET https://www.example.com/test.css", "200 OK", "text/css;charset=ISO-8859-1", "", None),
        ];
        for (thresholds, request, status, kind, headers, expected) in cases {
            for threshold in thresholds {
                let head = format!("HTTP/1.1 {status}\nServer: Apache-Coyote/1.1\n{headers}Content-Type: {kind}");
                let found = hits_at(rule(10015), *threshold, &format!("{request} HTTP/1.1"), &format!("{head}\n\n<html></html>"));
                assert_eq!(found, expected.map(|x| CACHE_CONTROL.hit().param("cache-control").evidence(x)).into_iter().collect::<Vec<_>>(), "{threshold:?} {request} {head}");
                assert_eq!(hits_at(rule(10015), *threshold, &format!("{request} HTTP/1.1"), &head), [], "no body");
            }
        }
    }

    #[test]
    fn a_response_from_a_cache_is_told() {
        let cases = [
            ("", None),
            ("X-Cache: MISS", None),
            ("X-Cache: ", None),
            ("X-Cache: HIT", Some((&CACHE_HIT, "HIT"))),
            ("X-Cache: HIT from cache.kolich.local", Some((&CACHE_HIT, "HIT from cache.kolich.local"))),
            ("X-Cache: HIT from proxy.domain.tld, MISS from proxy.local", Some((&CACHE_HIT, "HIT from proxy.domain.tld"))),
            ("X-Cache: MISS from proxy.local, hit from b\nAge: 1", Some((&CACHE_HIT, "hit from b"))),
            ("Age: ", None),
            ("Age: -1", None),
            ("Age: 24", Some((&AGED, "Age: 24"))),
            ("X-Cache: MISS\nAge: x\nAge: 0", Some((&AGED, "Age: 0"))),
        ];
        for (headers, expected) in cases {
            let found = hits(rule(10050), "GET http://example.com HTTP/1.1", &format!("HTTP/1.1 200 OK\n{headers}"));
            assert_eq!(found.iter().map(|h| (h.kind, h.evidence.as_str())).collect::<Vec<_>>(), expected.into_iter().collect::<Vec<_>>(), "{headers}");
            assert!(found.iter().all(|h| h.other.is_empty() == (h.kind.id == "10050-1")));
        }
    }

    fn storable(request: &str, response: &str) -> (&'static str, String, String) {
        let found = hits(rule(10049), request, response);
        assert_eq!(found.len(), 1, "{response}");
        (found[0].kind.id, found[0].evidence.clone(), found[0].other.clone())
    }

    #[test]
    fn what_a_cache_may_give_to_others_is_told() {
        const PLAIN: &str = "GET /fred/ HTTP/1.1";
        const AUTHORIZED: &str = "GET /fred/ HTTP/1.1\nAuthorization: basic";
        let dates = |expires: &str| format!("Expires: Wed, 02 Oct 2019 {expires}:00:00 GMT\nDate: Wed, 02 Oct 2019 07:00:00 GMT");
        let mut cases = vec![
            (PLAIN, 207, format!("Cache-Control: must-revalidate\n{}", dates("08")), "Wed, 02 Oct 2019 08:00:00 GMT"),
            (PLAIN, 207, "Cache-Control: public".into(), ""),
            (PLAIN, 207, "Cache-Control: max-age=100".into(), "max-age=100"),
            (PLAIN, 207, "Cache-Control: s-maxage=100".into(), "s-maxage=100"),
            (AUTHORIZED, 200, "Cache-Control: must-revalidate".into(), ""),
            (AUTHORIZED, 200, "Cache-Control: public".into(), ""),
            (AUTHORIZED, 200, "Cache-Control: s-maxage=100".into(), "s-maxage=100"),
            (PLAIN, 200, "Cache-Control: s-maxage=100, public".into(), "s-maxage=100"),
            (PLAIN, 200, format!("Cache-Control: public\n{}", dates("08")), "Wed, 02 Oct 2019 08:00:00 GMT"),
            (PLAIN, 200, format!("Cache-Control: public\n{}", dates("06")), ""),
            (PLAIN, 200, "Cache-Control: max-age=x, max-age=5".into(), "max-age=5"),
            (PLAIN, 200, "Cache-Control: s-maxage=5, s-maxage=6, max-age=7".into(), "max-age=7"),
        ];
        cases.extend(KEPT.map(|status| (PLAIN, status, "Cache-Control: must-revalidate".to_string(), "")));
        cases.extend(
            ["max-age=100,public", "max-age=100,", "public,max-age=100,", "max-age=100 ,public", "max-age=100 , public", "max-age=100, public"]
                .map(|value| (PLAIN, 200, format!("Cache-Control: {value}"), "max-age=100")),
        );
        for (request, status, headers, evidence) in cases {
            let (id, found, _) = storable(request, &format!("HTTP/1.1 {status} OK\n{headers}"));
            assert_eq!((id, found.as_str()), ("10049-3", evidence), "{status} {headers}");
        }
        let other = |headers: &str| storable(PLAIN, &format!("HTTP/1.1 200 OK\nCache-Control: public\n{headers}")).2;
        assert!(other("").starts_with("In the absence of an explicitly specified caching lifetime"));
        assert!(other("Cache-Control: max-age=1, max-age=2").starts_with("In the absence"));
        assert!(other("Expires: 0").starts_with("In the absence"));
        assert!(other(&dates("06")).starts_with("The response is stale, and stale responses are not configured"));
    }

    #[test]
    fn what_a_cache_may_not_give_to_others_is_told() {
        let rest = "Pragma: must-revalidate,no-cache\nContent-Type: text/xml;charset=UTF-8\nExpires: 0\nDate: Wed, 02 Oct 2019 07:00:00 GMT";
        let cases = [
            ("GET", 200, "must-revalidate,private", "10049-3", ""),
            ("GET", 200, "s-maxage=600,max-age=0", "10049-3", "s-maxage=600,max-age=0"),
            ("GET", 200, "s-maxage=600, max-age=0", "10049-3", "s-maxage=600"),
            ("GET", 200, "s-maxage=600 ,max-age=0", "10049-3", "s-maxage=600"),
            ("GET", 200, "s-maxage=600 , max-age=0", "10049-3", "s-maxage=600"),
            ("GET", 200, "s-maxage=600", "10049-3", "s-maxage=600"),
            ("GET", 200, "s-maxage=600,", "10049-3", "s-maxage=600"),
            ("GET", 200, "max-age=0,s-maxage=600", "10049-2", "max-age=0,s-maxage=600"),
            ("GET", 200, "must-revalidate, max-age=0", "10049-2", "must-revalidate"),
            ("PUT", 200, "public", "10049-1", "PUT "),
            ("GET", 600, "public", "10049-1", "600"),
            ("GET", 200, "public, No-Store", "10049-1", "No-Store"),
            ("POST", 200, "private, max-age=5", "10049-1", "private"),
            ("GET", 200, "no-cache, max-age=5", "10049-2", "no-cache"),
        ];
        for (method, status, control, id, evidence) in cases {
            let (found, shown, _) = storable(&format!("{method} /fred/ HTTP/1.1"), &format!("HTTP/1.1 {status} OK\nCache-Control: {control}\n{rest}"));
            assert_eq!((found, shown.as_str()), (id, evidence), "{method} {status} {control}");
        }
        assert_eq!(storable("GET / HTTP/1.1", "HTTP/1.1 302 Found").1, "302");
        assert_eq!(storable("GET / HTTP/1.1\nCache-Control: no-store", "HTTP/1.1 200 OK").1, "no-store");
        assert_eq!(storable("GET / HTTP/1.1\nAuthorization: basic", "HTTP/1.1 200 OK\nCache-Control: max-age=5").1, "authorization:");
        assert_eq!(hits(rule(10049), "GET / HTTP/1.1", "HTTP/1.1 200 OK\nCache-Control: s-maxage=x"), []);
    }

    #[test]
    fn dates_are_read_in_every_form() {
        let forms = ["Sun, 06 Nov 1994", "Sun, 06-Nov-1994", "Sunday, 06-Nov-1994", "Sunday, 06-Nov-94", "Sun, 06-Nov-94"].map(|day| format!("{day} 08:49:37 GMT"));
        for date in forms.iter().map(String::as_str).chain(["Sun Nov  6 08:49:37 1994"]) {
            assert_eq!(timestamp(date), Some(784_111_777), "{date}");
        }
        assert_eq!(timestamp("Tue, 01-Jan-30 00:00:00 GMT"), Some(1_893_456_000));
        for date in ["", "Unknown Format", "0", "-1", "Mon, 06 Nov 1994 08:49:37 GMT", "\u{e9} GMT"] {
            assert_eq!(timestamp(date), None, "{date}");
        }
    }
}
