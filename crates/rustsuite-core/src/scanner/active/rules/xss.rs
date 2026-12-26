//! Reflected cross-site scripting, found when a value with markup in it comes back in the page unescaped. Ported from ZAP's
//! active rule 40012.

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Exchange, Kind, Maturity, Severity, Threshold};

pub static RULE: Rule = Rule { id: 40012, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "40012",
    name: "Cross Site Scripting (Reflected)",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "A value from the request is written into the page without being escaped, so an attacker can place HTML or script of their own in it. A victim who follows a crafted link then runs that script in their own session, which can read their cookies, act as them, or rewrite the page. Here a value that held angle brackets and quotes came back in the response with those characters intact.",
    solution: "Escape user input for the place it is written into: HTML-escape it for element text, attribute-escape it inside an attribute, and so on. Prefer a template engine or framework that escapes by default. A Content-Security-Policy that forbids inline script limits the harm if something slips through.",
    references: &[
        "https://owasp.org/www-community/attacks/xss/",
        "https://cheatsheetseries.owasp.org/cheatsheets/Cross_Site_Scripting_Prevention_Cheat_Sheet.html",
        "https://cwe.mitre.org/data/definitions/79.html",
    ],
    cwe: 79,
    wasc: 8,
};

/// A tag of our own that no page would carry, with the characters that matter for an injection: if it comes back whole, the
/// value is written into HTML unescaped.
const PROBE: &str = "<rsXss>";
/// Also tried: breaking out of an attribute or a script string first.
const BREAKOUTS: [&str; 3] = ["", "\">", "';"];

fn scan(attack: &Attack, param: &Param) {
    // Only where the answer is drawn as a page; a value echoed in JSON or a download is not script.
    if !is_html(attack.original()) {
        return;
    }
    let breakouts: &[&str] = if attack.threshold() <= Threshold::Medium { &BREAKOUTS } else { &BREAKOUTS[..1] };
    for lead in breakouts {
        if attack.stopped() {
            return;
        }
        let payload = format!("{lead}{PROBE}");
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if is_html(response.exchange()) && response.body().contains(PROBE) {
            let hit = KIND.hit().param(param.to_string()).evidence(PROBE).other(format!("The value {} came back in the page with its angle brackets unescaped.", show(&payload)));
            attack.raise(hit, &response);
            return;
        }
    }
}

/// Whether the exchange is served as HTML.
fn is_html(exchange: &Exchange) -> bool {
    exchange.header("Content-Type").map(|ct| ct.to_ascii_lowercase()).is_none_or(|ct| ct.contains("html") || ct.contains("xml") || ct.is_empty())
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, percent_decode, scan_one};
    use super::*;

    fn reflect(encode: bool) -> Vec<crate::issues::Issue> {
        let site = Site::serve(move |request| {
            // Pull q= from the request line and echo it, escaped or not.
            let value = request.lines().next().and_then(|l| l.split("q=").nth(1)).and_then(|v| v.split([' ', '&']).next()).map(percent_decode).unwrap_or_default();
            let shown = if encode { value.replace('<', "&lt;").replace('>', "&gt;") } else { value };
            let body = format!("<html><body>Hello {shown}</body></html>");
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        scan_one(&site, &RULE, &format!("GET /s?q=hi HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port))
    }

    #[test]
    fn a_value_echoed_unescaped_is_reflected_xss() {
        let found = reflect(false);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "Cross Site Scripting (Reflected)");
    }

    #[test]
    fn a_value_that_is_escaped_raises_nothing() {
        assert!(reflect(true).is_empty());
    }
}
