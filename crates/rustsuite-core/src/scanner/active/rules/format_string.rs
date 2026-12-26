//! Format string errors: a value reaches a C-style formatting function (`printf` and the like) as the format itself, so
//! specifiers such as `%s` or `%n` read or write memory and can crash the program. Ported from ZAP's active rule 30002.

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity};

pub static RULE: Rule = Rule { id: 30002, name: KIND.name, maturity: Maturity::Beta, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "30002",
    name: "Format String Error",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "A value from the request seems to be used as the format argument of a C-style formatting function, so format specifiers in it (for example `%s` or `%n`) are acted on rather than printed. This can read or overwrite memory and crash the program, and in some cases lets an attacker run code. Here a value made only of specifiers made the server fail where a plain value of the same length did not.",
    solution: "Never pass user input as the format argument. Use a constant format and put the value in as a formatted argument, for example `printf(\"%s\", value)` rather than `printf(value)`.",
    references: &["https://owasp.org/www-community/attacks/Format_string_attack", "https://cwe.mitre.org/data/definitions/134.html"],
    cwe: 134,
    wasc: 6,
};

/// Specifiers that read far down the stack, and `%n`, which writes.
const PROBE: &str = "%s%s%s%s%s%s%s%s%s%s%n%n%n%n%n%n%n%n%n%n";
/// A harmless value of the same length, so a server that simply dislikes long values is not blamed.
const CONTROL: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

fn scan(attack: &Attack, param: &Param) {
    // Only if the plain request did not already fail.
    if attack.original().status() >= 500 {
        return;
    }
    if attack.stopped() {
        return;
    }
    let Some(probe) = attack.send(&attack.inject(param, PROBE)) else { return };
    // The specifiers must be what broke it, not the length: a same-length plain value must come back fine.
    if probe.status() >= 500 {
        let Some(control) = attack.send(&attack.inject(param, CONTROL)) else { return };
        if control.status() < 500 {
            let hit = KIND.hit().param(param.to_string()).evidence(format!("HTTP {}", probe.status())).other(format!(
                "The format specifiers {} made the server fail ({}), where {} of the same length did not.",
                show(PROBE),
                probe.status(),
                show(CONTROL)
            ));
            attack.raise(hit, &probe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, scan_one};
    use super::*;

    fn on(settings: &crate::core::Settings) {
        // A beta rule is off until turned on.
        RULE.set_threshold(settings, Some(crate::scanner::Threshold::Medium));
    }

    #[test]
    fn a_value_of_specifiers_that_crashes_the_server_is_a_format_string_error() {
        let _ = on; // the harness turns the one rule on for us
        let site = Site::serve(|request| {
            let line = request.lines().next().unwrap_or("").to_string();
            let fails = line.contains("%n") || line.contains("%25n");
            if fails {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".to_string()
            } else {
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\nok".to_string()
            }
        });
        let found = scan_one(&site, &RULE, &format!("GET /greet?name=bob HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "Format String Error");
    }

    #[test]
    fn a_server_that_dislikes_long_values_in_general_raises_nothing() {
        let site = Site::serve(|request| {
            // Fails on any long value, specifiers or not, so it is not a format string bug.
            let long = request.lines().next().map(|l| l.len() > 40).unwrap_or(false);
            if long { "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\n\r\n".to_string() } else { "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_string() }
        });
        let found = scan_one(&site, &RULE, &format!("GET /greet?name=bob HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "{found:?}");
    }
}
