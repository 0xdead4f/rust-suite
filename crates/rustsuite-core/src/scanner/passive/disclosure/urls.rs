//! Rules on what a URL takes along: into logs and histories, and in the Referer to other sites.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use fancy_regex::Regex;

use super::kinds::*;
use super::{first, first_word, pattern};
use crate::core::{Bytes, HttpService, JavaPattern};
use crate::scanner::{Exchange, Hit, Severity, Threshold};

const SENSITIVE: &[&str] = &["user", "username", "pass", "password", "pwd", "token", "ticket", "session", "jsessionid", "sessionid"];

/// The parameters that ZAP takes for session IDs.
const SESSION_IDS: [&str; 11] = ["asp.net_sessionid", "aspsessionid", "siteserver", "cfid", "cftoken", "jsessionid", "phpsessid", "sessid", "sid", "viewstate", "zenid"];
const SHORTEST_ID: usize = 8;

/// Of the regex crate alone: a query may be long, and `fancy_regex` gives up on one where a pattern has `\b`.
fn whole_words(re: &str) -> regex::Regex {
    regex::Regex::new(&format!(r"(?-u)\b(?:{re})\b")).expect("static pattern")
}

static CARD: LazyLock<regex::Regex> = LazyLock::new(|| {
    whole_words(r"4[0-9]{12}(?:[0-9]{3})?|5[1-5][0-9]{14}|6(?:011|5[0-9][0-9])[0-9]{12}|3[47][0-9]{13}|3(?:0[0-5]|[68][0-9])[0-9]{11}|(?:2131|1800|35\d{3})\d{11}")
});
static EMAIL: LazyLock<regex::Regex> = LazyLock::new(|| whole_words(r"[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,4}"));
static SOCIAL_SECURITY: LazyLock<regex::Regex> = LazyLock::new(|| whole_words("[0-9]{3}-[0-9]{2}-[0-9]{4}"));

/// Names and values, decoded, each pair once and in order.
fn query(e: &Exchange) -> BTreeSet<(String, String)> {
    url::form_urlencoded::parse(&Bytes::bytes(&e.request.query())).into_owned().collect()
}

pub fn sensitive_url(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    for (name, value) in query(e) {
        let hit = |evidence: &str, other: &str| SENSITIVE_URL.hit().param(&name).evidence(evidence).other(other);
        hits.extend(first_word(&name, SENSITIVE).map(|word| {
            let word = word.to_ascii_lowercase();
            hit(&name, &format!("The URL contains potentially sensitive information. The following string was found via the pattern: {word}\n{name}"))
        }));
        hits.extend(CARD.is_match(&value).then(|| hit(&value, "The URL appears to contain credit card information.")));
        hits.extend(EMAIL.is_match(&value).then(|| hit(&value, "The URL contains email address(es).")));
        hits.extend(SOCIAL_SECURITY.is_match(&value).then(|| hit(&value, "The URL appears to contain US Social Security Number(s).")));
    }
}

pub fn sensitive_referrer(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let referrers = e.request.headers("Referer");
    let same_site = |url: &String| url.starts_with('/') || HttpService::parse(url).is_some_and(|from| from.host().eq_ignore_ascii_case(e.host()));
    if referrers.first().is_none_or(same_site) {
        return;
    }
    let hit = |evidence: &str, other: &str| SENSITIVE_REFERRER.hit().evidence(evidence).other(other);
    for url in &referrers {
        let find = |re: &regex::Regex| re.find(url).map(|m| m.as_str());
        hits.extend(first_word(url, SENSITIVE).map(|word| hit(word, "The URL in the HTTP referrer header field appears to contain sensitive information.")));
        hits.extend(find(&CARD).filter(|card| is_luhn(card)).map(|card| hit(card, "The URL in the HTTP referrer header field appears to contain credit card information.")));
        hits.extend(find(&EMAIL).map(|email| hit(email, "The URL in the HTTP referrer header field contains email address(es).")));
        hits.extend(find(&SOCIAL_SECURITY).map(|number| hit(number, "The URL in the HTTP referrer header field appears to contain US Social Security Number(s).")));
    }
}

/// Whether the last digit of a card's number fits the others.
fn is_luhn(digits: &str) -> bool {
    let sum: u32 = digits.chars().rev().filter_map(|c| c.to_digit(10)).enumerate().map(|(i, digit)| if i % 2 == 0 { digit } else { digit * 2 / 10 + digit * 2 % 10 }).sum();
    sum.is_multiple_of(10)
}

pub fn session_id(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static IN_PATH: LazyLock<Regex> = LazyLock::new(|| pattern(&format!(r"jsessionid=[\dA-Z]{{{SHORTEST_ID},}}"), JavaPattern::CASE_INSENSITIVE));
    /// By `src` and `href`, and by what a script assigns to an address or calls with one.
    static LINKS: LazyLock<[Regex; 3]> = LazyLock::new(|| {
        [r#"src\s*=\s*["']?"#, r#"href\s*=\s*["']?"#, r#"[=\(]\s*["']"#].map(|before| pattern(&format!(r"{before}https?://([\w\.\-_]+)"), JavaPattern::CASE_INSENSITIVE))
    });
    let is_id = |(name, value): &(String, String)| SESSION_IDS.contains(&name.to_lowercase().as_str()) && value.chars().count() > SHORTEST_ID;
    let before = hits.len();
    hits.extend(query(e).into_iter().filter(is_id).map(|(name, value)| SESSION_IN_QUERY.hit().param(name).evidence(value)));
    if hits.len() == before {
        let path = e.path();
        let Some(id) = first(&IN_PATH, &path) else { return };
        hits.push(SESSION_IN_PATH.hit().evidence(id));
    }
    // Only the first link that each pattern finds counts.
    let host = |re: &Regex| Some(re.captures(e.body()).ok()??.get(1)?.as_str().to_string());
    if let Some(host) = LINKS.iter().filter_map(host).find(|host| !host.eq_ignore_ascii_case(e.host())) {
        let risk = if e.is_https() { Severity::Medium } else { Severity::Low };
        hits.push(Hit { risk, ..SESSION_IN_REFERRER.hit().evidence(host) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::Confidence;
    use crate::scanner::passive::Rule;
    use crate::scanner::passive::testing::hits;

    const PAGE: &str = "HTTP/1.1 200 OK\nServer: Apache-Coyote/1.1\nContent-Type: text/plain\n\nSome text in the response, doesn't matter.\nLine 2\n";

    fn rule(id: u32) -> &'static Rule {
        super::super::RULES.iter().find(|r| r.id == id).unwrap()
    }

    #[test]
    fn sensitive_parameters_are_found() {
        let named = "The URL contains potentially sensitive information. The following string was found via the pattern: user\nUserName";
        for (query, found) in [
            ("foo?bar=whodat&UserName=Jonathon&what=up", Some(("UserName", "UserName", named))),
            ("?notused=45365", None),
            ("?docid=6011000990139424&hl=en", Some(("docid", "6011000990139424", "The URL appears to contain credit card information."))),
            ("?docid=123456&hl=en", None),
            ("?mailto=me&docid=example@gmail.com&hl=en", Some(("docid", "example@gmail.com", "The URL contains email address(es)."))),
            ("?docid=exampleatgmail.com&hl=en", None),
            ("?docid=000-00-0000&hl=en", Some(("docid", "000-00-0000", "The URL appears to contain US Social Security Number(s)."))),
            ("?docid=snn-no-test&hl=en", None),
            ("", None),
        ] {
            let hits = hits(rule(10024), &format!("GET http://example.com/{query} HTTP/1.1"), PAGE);
            assert_eq!(hits.iter().map(|h| (h.param.as_str(), h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(), Vec::from_iter(found), "{query}");
        }
    }

    #[test]
    fn what_a_referrer_gives_to_another_site_is_found() {
        let word = Some(("pass", "The URL in the HTTP referrer header field appears to contain sensitive information."));
        let card = "The URL in the HTTP referrer header field appears to contain credit card information.";
        for (referrer, found) in [
            ("http://example.com/?password=whatsup&hl=en", None),
            ("/my-page?password=whatsup&hl=en", None),
            ("http://%Jexample.org/?password=whatsup&hl=en", word),
            ("http:example/bar?password=whatsup&hl=en", word),
            ("http://example.org/?passWord=whatsup&hl=en", word),
            ("http://example.org/?words=whatsup&hl=en", None),
            ("http://example.org/?docid=6011000990139424&hl=en", Some(("6011000990139424", card))),
            ("http://example.org/?docid=6011000990139425&hl=en", None),
            ("http://example.org/?docid=applepie&hl=en", None),
            ("http://example.org/?docid=example@gmail.com&hl=en", Some(("example@gmail.com", "The URL in the HTTP referrer header field contains email address(es)."))),
            ("http://example.org/?docid=examplegmail.com&hl=en", None),
            ("http://example.org/?docid=000-00-0000&hl=en", Some(("000-00-0000", "The URL in the HTTP referrer header field appears to contain US Social Security Number(s)."))),
            ("http://example.org/?docid=ssn-no-here&hl=en", None),
        ] {
            let hits = hits(rule(10025), &format!("GET http://example.com/ HTTP/1.1\nReferer: {referrer}"), PAGE);
            assert_eq!(hits.iter().map(|h| (h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(), Vec::from_iter(found), "{referrer}");
        }
        assert!(hits(rule(10025), "GET http://example.com/?password=whatsup&hl=en HTTP/1.1", PAGE).is_empty());
        let as_sent = hits(rule(10025), "GET http://example.com/ HTTP/1.1\nReferer: http://example.org/?PassWord=x", PAGE);
        assert_eq!(as_sent[0].evidence, "Pass");
    }

    #[test]
    fn a_session_id_in_a_url_is_found() {
        for (url, found) in [
            ("http://example.com/foo?jsessionid=1A53063", None),
            ("http://example.com/foo?jsessionid=1A530637289A03B07199A44E8D531427", Some(("3-1", "jsessionid", "1A530637289A03B07199A44E8D531427"))),
            ("https://example.com/foo?jsessionid=1A530637289A03B07199A44E8D531427", Some(("3-1", "jsessionid", "1A530637289A03B07199A44E8D531427"))),
            ("https://example.com/", None),
            ("https://example.com/session/foo?session=false", None),
            ("https://example.com:4443/foo?jsessionid=1a530637289b03x07199de8D531427", Some(("3-1", "jsessionid", "1a530637289b03x07199de8D531427"))),
            ("http://tld.gtld/fred;JSESSIONID=asdfasdfasdf1234?foo=bar", Some(("3-2", "", "JSESSIONID=asdfasdfasdf1234"))),
            ("http://example.com/foo?CFiD=1A530637289A03B07199A44E8D531427", Some(("3-1", "CFiD", "1A530637289A03B07199A44E8D531427"))),
        ] {
            let hits = hits(rule(3), &format!("GET {url} HTTP/1.1"), PAGE);
            assert_eq!(hits.iter().map(|h| (h.kind.id, h.param.as_str(), h.evidence.as_str())).collect::<Vec<_>>(), Vec::from_iter(found), "{url}");
            assert!(hits.iter().all(|h| (h.risk, h.confidence) == (Severity::Medium, Confidence::Certain)));
        }
    }

    #[test]
    fn a_link_to_another_host_gives_the_session_id_away() {
        for (origin, body, risk) in [
            ("https://example.com", "<p><a href=\"https://www.example.org/html/\">Testing ZAP</a></p>", Some(Severity::Medium)),
            ("https://example.com:8888", "<p><a href=\"https://www.example.org/html/\">Testing ZAP</a></p>", Some(Severity::Medium)),
            ("http://example.com", "<p><a href=\"https://www.example.org/html/\">Testing ZAP</a></p>", Some(Severity::Low)),
            ("https://example.com", "<p><a href=https://www.example.org/html/hello>Testing ZAP</a></p>", Some(Severity::Medium)),
            ("https://example.com", "<a href=\"default.jsp\">\n <img src=\"https://www.example.org/images/smiley.gif\" alt=\"HTML tutorial\">\n</a>", Some(Severity::Medium)),
            ("https://example.com", "<script>window.open('https://www.example.org/')</script>", Some(Severity::Medium)),
            ("https://example.com", "<p><a href=\"https://example.com/html/\">Testing ZAP</a></p>", None),
            ("https://example.com", "<p><a href=\"default.jsp\">\n <img src=\"smiley.gif\" alt=\"HTML tutorial\">\n</a></p>", None),
            ("https://example.com", "<h2 id=\"C4\">Chapter 4</h2><p><a href=\"#C4\">Jump to Chapter 4</a></p>", None),
        ] {
            let request = format!("GET {origin}/foo?jsessionid=1A530637289A03B07199A44E8D531427 HTTP/1.1");
            let hits = hits(rule(3), &request, &format!("HTTP/1.1 200 OK\nContent-Type: text/plain\n\n<html>\n<body>\n<h2>HTML Links</h2>\n{body}\n</body>\n</html>"));
            assert_eq!(hits[0].kind.id, "3-1");
            let links: Vec<_> = hits[1..].iter().map(|h| (h.kind.id, h.evidence.as_str(), h.confidence, h.risk)).collect();
            assert_eq!(links, Vec::from_iter(risk.map(|risk| ("3-3", "www.example.org", Confidence::Firm, risk))), "{body}");
        }
    }
}
