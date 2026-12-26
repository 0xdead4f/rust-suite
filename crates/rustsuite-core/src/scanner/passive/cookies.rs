//! Rules on the cookies that a response sets: their HttpOnly, Secure and SameSite attributes, and how wide their domain is.

use std::sync::LazyLock;

use chrono::{Datelike, Month, NaiveDate, Utc, Weekday};

use super::Rule;
use crate::core::{Bytes, JavaPattern};
use crate::scanner::{Confidence, Exchange, Hit, Kind, Maturity, Severity, Threshold};

pub static RULES: &[Rule] = &[
    Rule { id: 10010, name: HTTP_ONLY.name, maturity: Maturity::Release, check: |e, _, hits| hits.extend(without(e, "HttpOnly", &HTTP_ONLY)) },
    Rule {
        id: 10011,
        name: SECURE.name,
        maturity: Maturity::Release,
        check: |e, _, hits| {
            if e.is_https() {
                hits.extend(without(e, "Secure", &SECURE));
            }
        },
    },
    Rule { id: 10054, name: NO_SAME_SITE.name, maturity: Maturity::Release, check: check_same_site },
    Rule { id: 90033, name: LOOSE.name, maturity: Maturity::Release, check: check_scope },
];

static HTTP_ONLY: Kind = Kind {
    id: "10010",
    name: "Cookie No HttpOnly Flag",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "A cookie has been set without the HttpOnly flag, which means that the cookie can be accessed by JavaScript. If a malicious script can be run on this page then the cookie will be accessible and can be transmitted to another site. If this is a session cookie then session hijacking may be possible.",
    solution: "Ensure that the HttpOnly flag is set for all cookies.",
    references: &["https://community.owasp.org/HttpOnly"],
    cwe: 1004,
    wasc: 13,
};

static SECURE: Kind = Kind {
    id: "10011",
    name: "Cookie Without Secure Flag",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "A cookie has been set without the secure flag, which means that the cookie can be accessed via unencrypted connections.",
    solution: "Whenever a cookie contains sensitive information or is a session token, then it should always be passed using an encrypted channel. Ensure that the secure flag is set for cookies containing such sensitive information.",
    references: &["https://wstg.owasp.org/v4.1/4-Web_Application_Security_Testing/06-Session_Management_Testing/02-Testing_for_Cookies_Attributes/"],
    cwe: 614,
    wasc: 13,
};

static NO_SAME_SITE: Kind = Kind {
    id: "10054-1",
    name: "Cookie without SameSite Attribute",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "A cookie has been set without the SameSite attribute, which means that the cookie can be sent as a result of a 'cross-site' request. The SameSite attribute is an effective counter measure to cross-site request forgery, cross-site script inclusion, and timing attacks.",
    solution: "Ensure that the SameSite attribute is set to either 'lax' or ideally 'strict' for all cookies.",
    references: &["https://datatracker.ietf.org/doc/html/draft-ietf-httpbis-cookie-same-site"],
    cwe: 1275,
    wasc: 13,
};

static SAME_SITE_NONE: Kind = Kind {
    id: "10054-2",
    name: "Cookie with SameSite Attribute None",
    description: "A cookie has been set with its SameSite attribute set to \"none\", which means that the cookie can be sent as a result of a 'cross-site' request. The SameSite attribute is an effective counter measure to cross-site request forgery, cross-site script inclusion, and timing attacks.",
    ..NO_SAME_SITE
};

static BAD_SAME_SITE: Kind = Kind {
    id: "10054-3",
    name: "Cookie with Invalid SameSite Attribute",
    description: "A cookie has been set with an invalid SameSite attribute value, which means that the cookie can be sent as a result of a 'cross-site' request. The SameSite attribute is an effective counter measure to cross-site request forgery, cross-site script inclusion, and timing attacks.",
    ..NO_SAME_SITE
};

static LOOSE: Kind = Kind {
    id: "90033",
    name: "Loosely Scoped Cookie",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "Cookies can be scoped by domain or path. This check is only concerned with domain scope.The domain scope applied to a cookie determines which domains can access it. For example, a cookie can be scoped strictly to a subdomain e.g. www.nottrusted.com, or loosely scoped to a parent domain e.g. nottrusted.com. In the latter case, any subdomain of nottrusted.com can access the cookie. Loosely scoped cookies are common in mega-applications like google.com and live.com. Cookies set from a subdomain like app.foo.bar are transmitted only to that domain by the browser. However, cookies scoped to a parent-level domain may be transmitted to the parent, or any subdomain of the parent.",
    solution: "Always scope cookies to a FQDN (Fully Qualified Domain Name).",
    references: &[
        "https://datatracker.ietf.org/doc/html/rfc6265#section-4.1",
        "https://wstg.owasp.org/v4.1/4-Web_Application_Security_Testing/06-Session_Management_Testing/02-Testing_for_Cookies_Attributes/",
        "https://code.google.com/archive/p/browsersec/wikis/Part2.wiki",
    ],
    cwe: 565,
    wasc: 15,
};

/// The cookies that are here to stay and lack the attribute `flag`.
fn without(e: &Exchange, flag: &str, kind: &'static Kind) -> impl Iterator<Item = Hit> {
    set_cookies(e)
        .filter(move |(_, cookie)| !attributes(cookie).any(|(name, _)| name.eq_ignore_ascii_case(flag)) && !is_expired(cookie))
        .map(move |(line, cookie)| hit(kind, line, cookie))
}

fn check_same_site(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    for (line, cookie) in set_cookies(e).filter(|(_, cookie)| !is_expired(cookie)) {
        let kind = match attribute(cookie, "SameSite") {
            None => &NO_SAME_SITE,
            Some(v) if v.eq_ignore_ascii_case("Strict") || v.eq_ignore_ascii_case("Lax") => continue,
            Some(v) if !v.eq_ignore_ascii_case("None") => &BAD_SAME_SITE,
            Some(_) if threshold == Threshold::High => continue,
            Some(_) => &SAME_SITE_NONE,
        };
        hits.push(hit(kind, line, cookie));
    }
}

/// One hit for all the cookies of the response that go to a domain above its host.
fn check_scope(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static DOMAIN: LazyLock<fancy_regex::Regex> = LazyLock::new(|| JavaPattern::compile(r"\bdomain\b\s*=\s*[^;]+", JavaPattern::CASE_INSENSITIVE).expect("static pattern"));
    let host = e.host().to_lowercase();
    let mut names = String::new();
    let mut evidence = None;
    for (_, header) in set_cookies(e) {
        // Some sites have commas for semicolons.
        let cookies = scopes(header).or_else(|| header.contains(',').then(|| scopes(&header.replace(',', ";")))?);
        for (name, domain) in cookies.into_iter().flatten() {
            let above = domain.strip_prefix('.').unwrap_or(&domain);
            if domain.is_empty() || !host.strip_suffix(above).is_some_and(|sub| sub.ends_with('.')) {
                continue;
            }
            names += &format!("Cookie name: {name}\n");
            evidence.get_or_insert_with(|| {
                let found = DOMAIN.find_iter(header).map_while(Result::ok).map(|m| m.as_str()).find(|m| m.to_lowercase().contains(&domain));
                found.unwrap_or_default()
            });
        }
    }
    if let Some(evidence) = evidence {
        hits.push(LOOSE.hit().evidence(evidence).other(format!("The origin domain used for comparison was:\n{}\n{names}", e.host())));
    }
}

/// Every `Set-Cookie` header of the response and then every `Set-Cookie2`: the whole line, and the value it ends with.
fn set_cookies(e: &Exchange) -> impl Iterator<Item = (&str, &str)> {
    ["Set-Cookie", "Set-Cookie2"].into_iter().flat_map(|header| {
        e.response_head().lines().skip(1).map(Bytes::trim).filter_map(move |line| {
            let (name, value) = line.split_once(':')?;
            Bytes::trim(name).eq_ignore_ascii_case(header).then(|| (line, Bytes::trim(value)))
        })
    })
}

/// The evidence is the header up to the cookie's name: its value may be a secret. A cookie without a name shows it.
fn hit(kind: &'static Kind, line: &str, cookie: &str) -> Hit {
    let name = cookie_name(cookie);
    let shown = if name.is_empty() { cookie.find(';').unwrap_or(cookie.len()) } else { name.len() };
    kind.hit().param(name).evidence(&line[..line.len() - cookie.len() + shown])
}

/// Empty for a cookie without one.
fn cookie_name(cookie: &str) -> &str {
    let pair = cookie.split_once(';').map_or(cookie, |(pair, _)| pair);
    pair.split_once('=').map_or("", |(name, _)| Bytes::trim(name))
}

/// The names of a cookie's attributes, each with its value if it has a `=`.
fn attributes(cookie: &str) -> impl Iterator<Item = (&str, Option<&str>)> {
    cookie.split(';').skip(1).map(|a| a.split_once('=').map_or((Bytes::trim(a), None), |(name, value)| (Bytes::trim(name), Some(Bytes::trim(value)))))
}

/// The value of the first attribute called `name` that has one.
fn attribute<'a>(cookie: &'a str, name: &str) -> Option<&'a str> {
    attributes(cookie).filter(|(n, _)| n.eq_ignore_ascii_case(name)).find_map(|(_, value)| value)
}

/// Whether setting the cookie deletes it. As in RFC 6265, a Max-Age that is a number goes before Expires. A date that
/// cannot be read is taken for a past one.
fn is_expired(cookie: &str) -> bool {
    if let Some(age) = attribute(cookie, "max-age") {
        let digits = age.strip_prefix('-').unwrap_or(age);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            return digits.len() < age.len() || digits.bytes().all(|b| b == b'0');
        }
    }
    attribute(cookie, "expires").is_some_and(|date| http_date(date).is_none_or(|at| at < Utc::now().timestamp()))
}

/// The seconds since 1970 of a date in one of the forms that HTTP has known.
fn http_date(text: &str) -> Option<i64> {
    // A zone may have a name: it counts as UTC, as it does for a browser. A few hours make no difference here.
    static FORMS: LazyLock<[regex::Regex; 3]> = LazyLock::new(|| {
        [
            r"(?i)^(?:(?<weekday>[a-z]{3}), )?(?<day>[0-9]{1,2}) (?<month>[a-z]{3}|[0-9]{1,2}) (?<year>[0-9]{4,6}) (?<h>[0-9]{1,2}):(?<m>[0-9]{1,2})(?::(?<s>[0-9]{1,2}))? (?:GMT|(?<offset>[+-][0-9]{4}))$",
            r"(?i)^(?<weekday>[a-z]+), (?<day>[0-9]{1,2})-(?<month>[a-z]+|[0-9]{1,2})-(?<year>[0-9]{1,6}) (?<h>[0-9]{1,2}):(?<m>[0-9]{1,2}):(?<s>[0-9]{1,2}) (?:[a-z/_]+|(?:GMT|UTC|UT)?(?<offset>[+-][0-9]{2}:[0-9]{2}))$",
            r"^(?<weekday>[A-Z][a-z]{2}) (?<month>[A-Z][a-z]{2}) (?<day>[ 0-9][0-9]) (?<h>[0-9]{2}):(?<m>[0-9]{2}):(?<s>[0-9]{2}) (?<year>[0-9]{4})$",
        ]
        .map(|form| regex::Regex::new(form).expect("static pattern"))
    });
    let parts = FORMS.iter().find_map(|form| form.captures(text))?;
    let number = |name| parts.name(name).map_or(Some(0), |n| n.as_str().trim().parse::<u32>().ok());
    let mut year: i32 = parts["year"].parse().ok()?;
    if parts["year"].len() == 2 {
        // The one of its hundred years that started fifty years ago.
        let first = Utc::now().year() - 50;
        year = first + (year - first).rem_euclid(100);
    }
    let month = parts["month"].parse::<Month>().map(|m| m.number_from_month()).ok().or_else(|| number("month"))?;
    let date = NaiveDate::from_ymd_opt(year, month, number("day")?)?;
    if parts.name("weekday").is_some_and(|name| name.as_str().parse::<Weekday>() != Ok(date.weekday())) {
        return None;
    }
    let offset: i64 = parts.name("offset").map_or(Some(0), |o| o.as_str().replace(':', "").parse().ok())?;
    Some(date.and_hms_opt(number("h")?, number("m")?, number("s")?)?.and_utc().timestamp() - offset / 100 * 3600 - offset % 100 * 60)
}

/// The cookies of a header, each with its name and its domain in lower case, empty without one. By RFC 2109 a header has
/// several, with commas between them, where it has a version or a Max-Age but no Expires. `None` if one cannot be read.
fn scopes(header: &str) -> Option<Vec<(String, String)>> {
    let low = header.to_ascii_lowercase();
    let several = !low.contains("expires=") && (low.contains("version=") || low.contains("max-age"));
    let mut quoted = false;
    let cookies = header.split(|c| {
        quoted ^= c == '"';
        several && c == ',' && !quoted
    });
    cookies.map(scope).collect()
}

fn scope(cookie: &str) -> Option<(String, String)> {
    let cookie = cookie.trim_start_matches(';');
    let name = cookie_name(cookie);
    if name.is_empty() || name.starts_with('$') || !name.chars().all(|c| c.is_ascii_graphic() && c != ',') {
        return None;
    }
    let mut domain = None;
    for (name, value) in attributes(cookie) {
        let value = value.map(unquoted);
        match name.to_ascii_lowercase().as_str() {
            "domain" => domain = domain.or(value),
            "max-age" => drop(value?.parse::<i64>().ok()?),
            "version" if value.and_then(|v| v.parse::<i32>().ok()).is_some_and(|v| v != 0 && v != 1) => return None,
            _ => {}
        }
    }
    Some((name.to_string(), domain.unwrap_or_default().to_lowercase()))
}

fn unquoted(value: &str) -> &str {
    ['"', '\''].into_iter().find_map(|quote| value.strip_prefix(quote)?.strip_suffix(quote)).filter(|inner| !inner.is_empty()).unwrap_or(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing::{hits, hits_at};

    const PAST: &str = "Thu, 01 Jan 1970 00:00:00 GMT";

    fn rule(id: u32) -> &'static Rule {
        RULES.iter().find(|r| r.id == id).unwrap()
    }

    fn response(headers: &[&str]) -> String {
        format!("HTTP/1.1 200 OK\nServer: Apache-Coyote/1.1\n{}\nContent-Type: text/html;charset=ISO-8859-1\nContent-Length: 0\n\n", headers.join("\n"))
    }

    /// A date some days from now, in every form.
    fn in_days(days: i64) -> [String; 4] {
        let at = Utc::now() + chrono::Duration::days(days);
        ["%a, %d %b %Y %H:%M:%S GMT", "%a, %d-%b-%Y %H:%M:%S GMT", "%A, %d-%b-%y %H:%M:%S GMT", "%a %b %e %H:%M:%S %Y"].map(|form| at.format(form).to_string())
    }

    /// Ends of a cookie that delete it, and ends that do not.
    fn deleted_and_kept() -> [Vec<String>; 2] {
        let deleted = ["Max-Age=0", "expires=Thu, 01 Jan 1970 00:00:00 GMT", "expires=Thu, 01-Jan-1970 00:00:00 GMT"].map(String::from).to_vec();
        let mut kept = vec![format!("Expires={PAST}; Max-Age=3600")];
        kept.extend(in_days(365)[..2].iter().map(|date| format!("expires={date}")));
        [deleted, kept]
    }

    #[test]
    fn a_cookie_without_its_flag_is_raised() {
        const REQUEST: &str = "GET https://www.example.com/test/ HTTP/1.1";
        for (id, flag, other) in [(10010, "HttpOnly", "Secure"), (10011, "secure", "HttpOnly")] {
            let raised = |headers: &[&str]| hits(rule(id), REQUEST, &response(headers)).into_iter().map(|h| (h.param, h.evidence)).collect::<Vec<_>>();
            let test = [("test".to_string(), "Set-Cookie: test".to_string())];
            assert_eq!(raised(&["Set-Cookie: test=123; Path=/;"]), test);
            assert_eq!(raised(&["X-Other: 1"]), []);
            assert_eq!(raised(&[&format!("Set-Cookie: test=123; Path=/; {flag}")]), []);
            assert_eq!(raised(&[&format!("Set-Cookie: hasatt=test123; Path=/; {flag}; {other}"), "Set-Cookie: test=123; Path=/;"]), test);
            assert_eq!(raised(&["Set-Cookie: hasatt=test123; expires=Thu, 01-Jan-1970 00:00:00 GMT; Path=/;", "Set-Cookie: test=123; Path=/;"]), test);
            assert_eq!(raised(&["SET-COOKIE2:b=1", "set-cookie : a=1"]), [("a".into(), "set-cookie : a".into()), ("b".to_string(), "SET-COOKIE2:b".to_string())]);
            let [deleted, kept] = deleted_and_kept();
            for (ends, expected) in [(deleted, &[][..]), (kept, &test[..])] {
                for end in ends {
                    assert_eq!(raised(&[&format!("Set-Cookie: test=\"\"; {end}; Path=/; {other}")]), expected, "{end}");
                }
            }
        }
        assert_eq!(hits(rule(10011), "GET http://www.example.com/test/ HTTP/1.1", &response(&["Set-Cookie: test=123; Path=/;"])), []);
    }

    #[test]
    fn a_cookie_needs_a_strict_or_lax_same_site() {
        let check = |threshold, headers: &[&str], expected: &[&str]| {
            let raised = hits_at(rule(10054), threshold, "GET https://www.example.com/test/ HTTP/1.1", &response(headers));
            assert_eq!(raised.iter().map(|h| h.kind.id).collect::<Vec<_>>(), expected, "{headers:?}");
            assert!(raised.iter().all(|h| (h.param.as_str(), h.evidence.as_str()) == ("test", "set-cookie: test")));
        };
        for (end, expected) in [
            ("", &["10054-1"][..]),
            ("; SameSite=none", &["10054-2"]),
            ("; SameSite=None", &["10054-2"]),
            ("; SameSite=nonE", &["10054-2"]),
            ("; SameSite=Lax", &[]),
            ("; SameSite=strICt", &[]),
            ("; SameSite=badVal", &["10054-3"]),
            ("; SameSite", &["10054-1"]),
            ("; SameSite=", &["10054-3"]),
        ] {
            check(Threshold::Medium, &[&format!("set-cookie: test=123; Path=/{end}")], expected);
        }
        check(Threshold::High, &["set-cookie: test=123; Path=/; SameSite=none"], &[]);
        check(Threshold::Medium, &["X-Other: 1"], &[]);
        check(Threshold::Medium, &["set-cookie: test=123; Path=/; SameSite=lax", "set-cookie: test=123; Path=/"], &["10054-1"]);
        check(Threshold::Medium, &["set-cookie: hasatt=test123; expires=Thu, 01-Jan-1970 00:00:00 GMT; Path=/", "set-cookie: test=123; Path=/;"], &["10054-1"]);
        let [deleted, kept] = deleted_and_kept();
        for (ends, expected) in [(deleted, &[][..]), (kept, &["10054-1"])] {
            for end in ends {
                check(Threshold::Medium, &[&format!("set-cookie: test=\"\"; {end}; Path=/")], expected);
            }
        }
        assert_eq!((SAME_SITE_NONE.name, BAD_SAME_SITE.name), ("Cookie with SameSite Attribute None", "Cookie with Invalid SameSite Attribute"));
    }

    #[test]
    fn a_cookie_for_a_domain_above_the_host_is_loosely_scoped() {
        // Host, cookies, the evidence and the names raised, if any.
        let table: &[(&str, &[&str], &str, &str)] = &[
            ("example.com", &[], "", ""),
            ("example.com", &["a=b;domain="], "", ""),
            (".local.test.com", &["a=b;"], "", ""),
            ("dev.test.org", &["a=b;domain=local.yahoo.com;"], "", ""),
            ("TesT.org", &["a=b;domain=tEst.org;"], "", ""),
            ("test.example.com", &["a=b;domain=test.example.com;"], "", ""),
            ("test.example.com", &["a=b;domain=example.com;"], "domain=example.com", "a"),
            ("example.com", &["a=b;domain=stage.example.com;"], "", ""),
            ("test.example.com", &["a=b;Domain = .example.com"], "Domain = .example.com", "a"),
            ("test.com", &["a=b;domain=.test.com;"], "", ""),
            ("deep.sub.example.com", &["a=b;domain=Example.com;"], "domain=Example.com", "a"),
            ("example.com", &["a=b;domain=com"], "domain=com", "a"),
            ("intranet", &["a=b;domain=subdomain.intranet"], "", ""),
            ("test.example.com", &["a=b;domain=.example.com"], "domain=.example.com", "a"),
            ("test.example.com", &["a=b;domain=.example.com", "c=d;domain=.example.com"], "domain=.example.com", "ac"),
            ("test.example.com", &["a=b;domain=.example.com", "c=d;domain=test.example.com"], "domain=.example.com", "a"),
            ("test.example.com", &["a=; Max-Age=0", "a=b;domain=.example.com"], "domain=.example.com", "a"),
            ("test.example.com", &["=nameless", "a=b;domain=.example.com"], "domain=.example.com", "a"),
            // Several in one header, with quotes, and commas where semicolons belong.
            ("a.b.c", &["a=1;domain=x.y;version=1,b=\"1,2\";domain=\"b.c\", c=3;domain=.c"], "domain=\"b.c\", c=3", "bc"),
            ("a.b.c", &["a=1;max-age=x,domain=b.c"], "", ""),
            ("a.b.c", &["a,b=1;domain=b.c"], "", ""),
            ("a.b.c", &["a=1;max-age=1,;domain=b.c"], "", ""),
            ("a.b.c", &["a=1;version=2;domain=b.c", "$a=1;domain=b.c", "a b=1;domain=b.c", "a;domain=b.c"], "", ""),
            ("a.b.c", &["a=1;domain;version=x;domain='b.c'"], "domain='b.c'", "a"),
        ];
        for (host, cookies, evidence, names) in table {
            let headers: Vec<String> = cookies.iter().map(|c| format!("Set-Cookie: {c}")).collect();
            let raised = hits(rule(90033), &format!("GET http://{host}/ HTTP/1.1"), &response(&headers.iter().map(String::as_str).collect::<Vec<_>>()));
            let cookies: String = names.chars().map(|name| format!("Cookie name: {name}\n")).collect();
            let hit = LOOSE.hit().evidence(*evidence).other(format!("The origin domain used for comparison was:\n{host}\n{cookies}"));
            assert_eq!(raised, if names.is_empty() { vec![] } else { vec![hit] }, "{host} {headers:?}");
        }
    }

    #[test]
    fn attributes_are_what_follows_the_cookie() {
        for (cookie, name, expected) in [
            ("", "Attribute1", false),
            ("Name=Value", "Attribute1", false),
            ("=Value; Attribute1; Attribute2=AV2; ;;", "Attribute1", true),
            ("Value; Attribute1; Attribute2=AV2; ;;", "Attribute1", true),
            ("Attribute1=Value; Attribute2=AV2", "Attribute1", false),
            ("Name=Attribute1; Attribute2=AV2", "Attribute1", false),
            ("Name=Value; Attribute2=Attribute1", "Attribute1", false),
            ("Cookie=Value; Attribute1; Attribute2=AV2", "Attribute1", true),
            ("Cookie=; Attribute1; Attribute2=AV2", "Attribute1", true),
            ("Cookie=Value; Attribute1; Attribute2=AV2", "Attribute2", true),
            ("Cookie=Value; Attribute1;  Attribute2  =AV2", "Attribute2", true),
            ("Cookie=Value; Attribute1; Attribute2=AV2", "aTtRiBuTe2", true),
        ] {
            let found = attributes(cookie).any(|(n, _)| n.eq_ignore_ascii_case(name));
            assert_eq!(found, expected, "{cookie}");
            assert_eq!(attribute(cookie, name).is_some(), expected && name != "Attribute1", "{cookie}");
        }
    }

    #[test]
    fn a_cookie_is_shown_up_to_its_name() {
        for (cookie, name, shown) in [
            ("foo; Attribute1", "", "foo"),
            ("foo", "", "foo"),
            ("foo; Attribute1; Attribute2=AV2", "", "foo"),
            ("name=value; Attribute1; Attribute2=AV2", "name", "name"),
            ("; Attribute=AV;", "", ""),
            (";", "", ""),
            ("value;", "", "value"),
            ("=value", "", "=value"),
            ("=value;", "", "=value"),
            ("=value; Attribute=AV;", "", "=value"),
            ("sessionId=38afes7a8", "sessionId", "sessionId"),
            ("sessionId=a3fWa; Expires=Wed, 21 Oct 2015 07:28:00 GMT", "sessionId", "sessionId"),
            ("sessionId=a3fWa; Max-Age=2592000", "sessionId", "sessionId"),
            ("sessionId=219ffwef9w0f; Domain=somecompany.pt", "sessionId", "sessionId"),
            ("sessionId=34d8g; SameSite=None; Secure; Path=/; Partitioned;", "sessionId", "sessionId"),
            ("sessionId=value123; HttpOnly", "sessionId", "sessionId"),
            ("sessionId=value123; Path=/lala/", "sessionId", "sessionId"),
        ] {
            let hit = hit(&HTTP_ONLY, &format!("Set-Cookie: {cookie}"), cookie);
            assert_eq!((hit.param.as_str(), hit.evidence), (name, format!("Set-Cookie: {shown}")), "{cookie}");
        }
    }

    #[test]
    fn a_cookie_expires_by_its_max_age_and_then_its_date() {
        let mut table = vec![(String::new(), false), ("name=value;".into(), false)];
        for past in ["Sun, 06 Nov 1994 08:49:37 GMT", "Sunday, 06-Nov-94 08:49:37 GMT", "Sun Nov  6 08:49:37 1994", "Unknown Format"] {
            table.push((format!("name=value; expires={past}"), true));
        }
        for future in in_days(1) {
            table.push((format!("name=value; expires={future}"), false));
            table.push((format!("name=value; Expires={future}; Max-Age=0"), true));
            table.push((format!("name=value; Expires={future}; Max-Age=abc"), false));
        }
        for age in ["0", "-1", "-0", "00", "-99999999999999999999", "-9223372036854775809"] {
            table.push((format!("name=value; Max-Age={age}"), true));
        }
        for age in ["3600", "99999999999999999999", "9223372036854775808"] {
            table.push((format!("name=value; Max-Age={age}"), false));
            table.push((format!("name=value; Expires={PAST}; Max-Age={age}"), false));
        }
        for age in ["", "-", "+1", "abc"] {
            table.push((format!("name=value; Max-Age={age}"), false));
            table.push((format!("name=value; Expires={PAST}; Max-Age={age}"), true));
        }
        table.extend(["name=value; max-age=0", "name=value; MAX-AGE=0", "name=value; Max-Age = 0", "name=value;Max-Age=0 ; Path=/"].map(|cookie| (cookie.into(), true)));
        for (cookie, expired) in table {
            assert_eq!(is_expired(&cookie), expired, "{cookie}");
        }
    }

    #[test]
    fn dates_come_in_several_forms() {
        const AT: i64 = 784_111_777;
        for (date, expected) in [
            ("Sun, 06 Nov 1994 08:49:37 GMT", Some(AT)),
            ("Sun, 06-Nov-1994 08:49:37 GMT", Some(AT)),
            ("Sunday, 06-Nov-94 08:49:37 GMT", Some(AT)),
            ("Sun Nov  6 08:49:37 1994", Some(AT)),
            ("", None),
            ("Unknown Format", None),
            ("6 nov 1994 8:49 GMT", Some(AT - 37)),
            ("Sun, 06 11 1994 08:49:37 +0130", Some(AT - 5400)),
            ("Sun, 06-Nov-1994 08:49:37 -01:30", Some(AT + 5400)),
            ("sunday, 6-november-1994 8:49:37 utc", Some(AT)),
            ("Fri, 31 Dec 9999 23:59:59 GMT", Some(253_402_300_799)),
            // Not the day of that date.
            ("Mon, 06 Nov 1994 08:49:37 GMT", None),
            ("Mon Nov 13 08:49:37 1994", None),
            ("Sunday, 06 Nov 1994 08:49:37 GMT", None),
            ("Sun, 06 Nov 1994 08:49:37 UTC", None),
            ("06-Nov-1994 08:49:37 GMT", None),
            ("Sun, 06 Nov 1994 25:49:37 GMT", None),
            ("Sun, 00 Nov 1994 08:49:37 GMT", None),
            ("Sun, 06 Nov 999999 08:49:37 GMT", None),
            ("Sun Nov 6 08:49:37 1994", None),
        ] {
            assert_eq!(http_date(date), expected, "{date}");
        }
        // Two digits are a year of the hundred that started fifty years ago.
        for years in [-50, 49] {
            let day = NaiveDate::from_ymd_opt(Utc::now().year() + years, 1, 1).unwrap();
            let expected = day.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp();
            assert_eq!(http_date(&day.format("%a, %d-%b-%y 00:00:00 GMT").to_string()), Some(expected), "{day}");
        }
    }
}
