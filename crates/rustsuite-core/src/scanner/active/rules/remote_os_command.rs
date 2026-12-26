//! Remote OS command injection: a value reaches a shell, so an attacker can run commands on the server. Found by the output of
//! a command the rule asks for coming back in the response. Ported from ZAP's active rule 90020.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity, Threshold};

pub static RULE: Rule = Rule { id: 90020, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "90020",
    name: "Remote OS Command Injection",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "A value from the request is passed to a system shell, so characters such as `;`, `|`, `&` or backticks let an attacker add commands of their own that the server then runs. Here a command the scanner appended produced its output in the response, which shows the value reaches a shell.",
    solution: "Do not call a shell with user input. Use an API that takes the program and its arguments as a list, so the input is always an argument and never part of a command line. Where a shell cannot be avoided, use a strict allow-list for the value and reject shell metacharacters.",
    references: &[
        "https://owasp.org/www-community/attacks/Command_Injection",
        "https://cheatsheetseries.owasp.org/cheatsheets/OS_Command_Injection_Defense_Cheat_Sheet.html",
        "https://cwe.mitre.org/data/definitions/78.html",
    ],
    cwe: 78,
    wasc: 31,
};

/// The Unix password file, which `cat /etc/passwd` prints.
static PASSWD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"root:.{0,4}:0:0:").expect("static pattern"));
/// Part of what the Windows `type %SYSTEMROOT%\win.ini` prints.
const WIN_INI: &str = "[extensions]";

/// The ways a value may join a shell, each ending in a command that prints a known file. The leading forms break out of the
/// original value; the trailing ones chain after it.
fn payloads(value: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for read in ["cat /etc/passwd", "type %SYSTEMROOT%\\win.ini"] {
        let windows = read.starts_with("type");
        for sep in [";", "|", "&", "&&", "||", "\n"] {
            out.push((format!("{value}{sep}{read}"), windows));
        }
        out.push((format!("`{read}`"), windows));
        out.push((format!("$({read})"), windows));
    }
    out
}

fn hit_in(windows: bool, body: &str) -> Option<String> {
    if windows { body.contains(WIN_INI).then(|| WIN_INI.to_string()) } else { PASSWD.find(body).map(|m| m.as_str().to_string()) }
}

fn scan(attack: &Attack, param: &Param) {
    let base = attack.original().body().to_string();
    for (payload, windows) in payloads(param.value()) {
        if attack.stopped() {
            return;
        }
        // The backtick and $() forms only at a lower threshold: they fire in fewer shells and add requests.
        if attack.threshold() >= Threshold::High && (payload.starts_with('`') || payload.starts_with("$(")) {
            continue;
        }
        if hit_in(windows, &base).is_some() {
            continue;
        }
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if let Some(evidence) = hit_in(windows, response.body()) {
            let hit = KIND.hit().param(param.to_string()).evidence(evidence).other(format!("The value {} ran a command whose output came back in the response.", show(&payload)));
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
    fn a_command_whose_output_comes_back_is_command_injection() {
        let site = Site::serve(|request| {
            // A toy "shell": the decoded value is "run", and `cat /etc/passwd` prints the file.
            let ran = percent_decode(request.lines().next().unwrap_or("")).contains("cat /etc/passwd");
            let body = if ran { "root:x:0:0:root:/root:/bin/bash" } else { "<p>ok</p>" };
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        let found = scan_one(&site, &RULE, &format!("GET /ping?host=127.0.0.1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "Remote OS Command Injection");
    }

    #[test]
    fn a_page_that_runs_nothing_raises_nothing() {
        let site = Site::serve(|_| "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 5\r\n\r\n<p>ok".to_string());
        let found = scan_one(&site, &RULE, &format!("GET /ping?host=127.0.0.1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "{found:?}");
    }
}
