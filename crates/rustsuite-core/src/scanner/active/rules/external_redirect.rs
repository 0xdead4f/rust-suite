//! External redirect (open redirect): a value decides where the response sends the browser, so an attacker can point it at a
//! site of their own for phishing. Ported from ZAP's active rule 20019.

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity};

pub static RULE: Rule = Rule { id: 20019, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "20019",
    name: "External Redirect",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "A value from the request decides where the response redirects the browser, and it is not held to the site's own pages, so an attacker can send a victim who follows a crafted link on to a site of their own. This is used for phishing, since the link starts at a domain the victim trusts. Here a value naming an outside host made the response redirect there.",
    solution: "Do not let a value name a redirect destination. Where the destination must be chosen by the request, map an identifier to a known URL through an allow-list, or allow only relative paths and reject any value that names a host or scheme.",
    references: &["https://cheatsheetseries.owasp.org/cheatsheets/Unvalidated_Redirects_and_Forwards_Cheat_Sheet.html", "https://cwe.mitre.org/data/definitions/601.html"],
    cwe: 601,
    wasc: 38,
};

/// A host no site of the target would redirect to on its own. `.invalid` never resolves, so nothing is really sent there.
const HOST: &str = "rsredir.invalid";

/// The ways a value may name the outside host, some of which slip past a check that only looks for `http://`.
fn payloads() -> [String; 5] {
    [format!("https://{HOST}/"), format!("http://{HOST}/"), format!("//{HOST}/"), format!("https:/{HOST}/"), format!("https://{HOST}\\@example.com/")]
}

fn scan(attack: &Attack, param: &Param) {
    // Only a value that already points somewhere; a value that is not used as a URL is a waste of requests.
    for payload in payloads() {
        if attack.stopped() {
            return;
        }
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if let Some(evidence) = redirect_to_host(&response) {
            let hit = KIND.hit().param(param.to_string()).evidence(evidence).other(format!("The value {} made the response redirect to an outside host.", show(&payload)));
            attack.raise(hit, &response);
            return;
        }
    }
}

/// Whether the response sends the browser to [`HOST`], by a Location header or by a meta refresh or script in the body.
fn redirect_to_host(response: &super::super::Response) -> Option<String> {
    if let Some(location) = response.header("Location")
        && authority_of(&location).is_some_and(|host| host.eq_ignore_ascii_case(HOST))
    {
        return Some(format!("Location: {location}"));
    }
    // A meta refresh or a script assignment in the page. Read only the value right after the lead, as an address, so a
    // reflection of the payload elsewhere on the page next to an unrelated link is not taken for a redirect.
    let body = response.body().to_ascii_lowercase();
    for lead in ["url=", "location=", "location.href=", "location.replace(", "location =", "href="] {
        for (at, _) in body.match_indices(lead) {
            let after = body[at + lead.len()..].trim_start_matches(['"', '\'', ' ']);
            if authority_of(after).is_some_and(|host| host == HOST) {
                return Some(format!("redirect to {HOST} in the page"));
            }
        }
    }
    None
}

/// The host of a URL or a scheme-relative `//host/..` reference, lowercased, without credentials or port.
fn authority_of(location: &str) -> Option<String> {
    let rest = location.trim();
    let rest = rest.strip_prefix("https://").or_else(|| rest.strip_prefix("http://")).or_else(|| rest.strip_prefix("https:/")).or_else(|| rest.strip_prefix("//"))?;
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default();
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, percent_decode, scan_one};
    use super::*;

    #[test]
    fn a_value_that_sets_the_redirect_host_is_an_open_redirect() {
        let site = Site::serve(|request| {
            let to = request.lines().next().and_then(|l| l.split("url=").nth(1)).and_then(|v| v.split([' ', '&']).next()).map(percent_decode).unwrap_or_default();
            format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n")
        });
        let found = scan_one(&site, &RULE, &format!("GET /go?url=/home HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "External Redirect");
    }

    #[test]
    fn a_redirect_that_stays_on_the_site_raises_nothing() {
        let site = Site::serve(|_| "HTTP/1.1 302 Found\r\nLocation: /home\r\nContent-Length: 0\r\n\r\n".to_string());
        let found = scan_one(&site, &RULE, &format!("GET /go?url=/home HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn the_authority_is_read_from_a_url() {
        assert_eq!(authority_of("https://rsredir.invalid/x"), Some("rsredir.invalid".into()));
        assert_eq!(authority_of("//rsredir.invalid/"), Some("rsredir.invalid".into()));
        assert_eq!(authority_of("/home"), None);
    }
}
