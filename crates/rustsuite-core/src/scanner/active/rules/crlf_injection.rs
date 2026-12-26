//! CRLF injection: a value written into a response header without its line breaks removed lets an attacker add headers of
//! their own, or split the response. Ported from ZAP's active rule 40003.

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity};

pub static RULE: Rule = Rule { id: 40003, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "40003",
    name: "CRLF Injection",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "A value from the request is copied into a response header with its carriage return and line feed characters left in, so an attacker can end the header line early and add headers of their own, set cookies, or begin a second response (response splitting). Here a header the scanner smuggled through a value appeared in the response.",
    solution: "Strip or reject carriage return and line feed characters from any value that is written into a response header. Prefer the framework's own API for setting headers and cookies, which does this, over building header lines by hand.",
    references: &["https://owasp.org/www-community/attacks/HTTP_Response_Splitting", "https://cwe.mitre.org/data/definitions/113.html"],
    cwe: 113,
    wasc: 25,
};

/// A header of our own that no server would set on its own. If it shows up in the response, a value carried it there.
const MARKER: &str = "X-RustSuite-CRLF";
const VALUE: &str = "injected";

fn scan(attack: &Attack, param: &Param) {
    // A server that already sets our marker would fool the rule; it never would, but check to be sure.
    if attack.original().header(MARKER).is_some() {
        return;
    }
    // Both orders of the line break, since a server may normalise one of them.
    for breaker in ["\r\n", "\n", "\r\n\r\n"] {
        if attack.stopped() {
            return;
        }
        let payload = format!("{}{breaker}{MARKER}: {VALUE}", param.value());
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if response.header(MARKER).as_deref() == Some(VALUE) {
            let hit = KIND.hit().param(param.to_string()).evidence(format!("{MARKER}: {VALUE}")).other(format!("The value {} added a header to the response.", show(&payload)));
            attack.raise(hit, &response);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, percent_decode, scan_one};
    use super::*;

    #[test]
    fn a_value_that_adds_a_header_is_crlf_injection() {
        let site = Site::serve(|request| {
            // A vulnerable redirect: the `next` value is written into a Location header with its line breaks kept.
            let next = request.lines().next().and_then(|l| l.split("next=").nth(1)).and_then(|v| v.split([' ', '&']).next()).map(percent_decode).unwrap_or_default();
            format!("HTTP/1.1 302 Found\r\nLocation: /{next}\r\nContent-Length: 0\r\n\r\n")
        });
        let found = scan_one(&site, &RULE, &format!("GET /go?next=home HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "CRLF Injection");
    }

    #[test]
    fn a_value_with_its_line_breaks_stripped_raises_nothing() {
        let site = Site::serve(|request| {
            let next = request.lines().next().and_then(|l| l.split("next=").nth(1)).and_then(|v| v.split([' ', '&']).next()).map(percent_decode).unwrap_or_default();
            let safe = next.replace(['\r', '\n'], "");
            format!("HTTP/1.1 302 Found\r\nLocation: /{safe}\r\nContent-Length: 0\r\n\r\n")
        });
        let found = scan_one(&site, &RULE, &format!("GET /go?next=home HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "{found:?}");
    }
}
