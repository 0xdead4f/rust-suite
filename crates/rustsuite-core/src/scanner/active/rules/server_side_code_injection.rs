//! Server-side code injection: a value is run as program code on the server (a PHP `eval`, an ASP `Execute`, and the like).
//! Found by a value that prints the result of an arithmetic the scanner chose. Ported from ZAP's active rule 90019.

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity};

pub static RULE: Rule = Rule { id: 90019, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "90019",
    name: "Server Side Code Injection",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "A value from the request is run as program code on the server, for example because it reaches a PHP `eval`, an ASP `Execute`, or a similar call. An attacker can then run code of their own on the server. Here a value holding a small program printed the result of an arithmetic the scanner chose, which no static page would show.",
    solution: "Never run user input as code. Remove any `eval`, `Execute` or equivalent that takes request data. Where behaviour must be chosen by the request, map an identifier to a fixed branch in the code rather than building code from the value.",
    references: &["https://owasp.org/www-community/attacks/Code_Injection", "https://cwe.mitre.org/data/definitions/94.html"],
    cwe: 94,
    wasc: 20,
};

/// Two factors whose product is distinctive enough that it would not be in an ordinary page by chance.
const A: u32 = 1091;
const B: u32 = 1097;

/// Short programs that print `A*B`, each for a different language or a different way into one, including breaking out of a
/// string the value may sit inside.
fn payloads() -> Vec<String> {
    let product = format!("{A}*{B}");
    let mut out = Vec::new();
    for body in [format!("print({product});"), format!("echo {product};"), format!("response.write({product})"), format!("<?php print({product});?>"), format!("<?={product}?>")] {
        out.push(body.clone());
        out.push(format!("\";{body}//"));
        out.push(format!("';{body}//"));
    }
    out
}

fn scan(attack: &Attack, param: &Param) {
    let answer = (A * B).to_string();
    // A page that already holds the number cannot be told apart from one that computed it.
    if attack.original().body().contains(&answer) {
        return;
    }
    for payload in payloads() {
        if attack.stopped() {
            return;
        }
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if response.body().contains(&answer) {
            let hit = KIND.hit().param(param.to_string()).evidence(answer.clone()).other(format!("The value {} was run as code: it printed {A}×{B} = {answer}.", show(&payload)));
            attack.raise(hit, &response);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, scan_one};
    use super::*;

    #[test]
    fn a_value_that_is_run_as_code_is_code_injection() {
        let site = Site::serve(|request| {
            // A toy eval: if the value holds `print(1091*1097)`, the "server" computes it.
            let body = if request.contains("1091*1097") || request.contains("1091%2A1097") { (A * B).to_string() } else { "<p>hi</p>".to_string() };
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        let found = scan_one(&site, &RULE, &format!("GET /calc?expr=1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "Server Side Code Injection");
    }

    #[test]
    fn a_page_that_echoes_the_value_literally_raises_nothing() {
        let site = Site::serve(|request| {
            let expr = request.lines().next().and_then(|l| l.split("expr=").nth(1)).and_then(|v| v.split([' ', '&']).next()).unwrap_or("").to_string();
            let body = format!("<p>you asked for {expr}</p>");
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        let found = scan_one(&site, &RULE, &format!("GET /calc?expr=1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "the value is shown but not run: {found:?}");
    }
}
