//! Path traversal: a value that names a file reaches the filesystem, so `../` or an absolute path reads a file of the
//! attacker's choosing. Ported from ZAP's active rule 6.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity, Threshold};

pub static RULE: Rule = Rule { id: 6, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "6",
    name: "Path Traversal",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "A value from the request is used to build a filesystem path without being kept inside the intended folder, so a crafted value can walk out of it with `../` or name an absolute path and read a file the application never meant to serve. Here a value that pointed at a well-known system file brought that file's contents back in the response.",
    solution: "Do not pass user input to filesystem calls. Where a file must be chosen by the request, map an identifier to a known path through an allow-list rather than using the value as a path. If a path must be built, canonicalise it and check it still lies within the intended folder, and reject any input holding `..`, a leading slash or a drive letter.",
    references: &["https://owasp.org/www-community/attacks/Path_Traversal", "https://cwe.mitre.org/data/definitions/22.html"],
    cwe: 22,
    wasc: 33,
};

/// A Unix password file: `root:x:0:0:...`. Distinctive enough that it is not in an ordinary page.
static PASSWD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"root:.{0,4}:0:0:").expect("static pattern"));
/// The head of a Windows win.ini.
const WIN_INI: &str = "[extensions]";

/// The payloads, with what each reads. A few depths, since the rule does not know how deep the file sits.
fn payloads(value: &str) -> Vec<(String, Target)> {
    let mut out = Vec::new();
    let unix = ["/etc/passwd", "../../../../../../../../etc/passwd", "....//....//....//....//....//etc/passwd"];
    let windows = ["c:/windows/win.ini", "..\\..\\..\\..\\..\\..\\..\\..\\windows\\win.ini"];
    for p in unix {
        out.push((p.to_string(), Target::Passwd));
        out.push((format!("{value}{p}"), Target::Passwd));
    }
    for p in windows {
        out.push((p.to_string(), Target::WinIni));
    }
    out
}

#[derive(Clone, Copy)]
enum Target {
    Passwd,
    WinIni,
}

impl Target {
    fn matches(self, body: &str) -> bool {
        match self {
            Target::Passwd => PASSWD.is_match(body),
            Target::WinIni => body.contains(WIN_INI),
        }
    }
}

fn scan(attack: &Attack, param: &Param) {
    let base = attack.original().body().to_string();
    for (payload, target) in payloads(param.value()) {
        if attack.stopped() {
            return;
        }
        // At the high threshold, only the no-prefix absolute paths, which have the fewest false positives.
        if attack.threshold() >= Threshold::High && payload.contains("..") {
            continue;
        }
        if target.matches(&base) {
            continue; // Already on the plain page, so it is no proof.
        }
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if response.status() < 500 && target.matches(response.body()) {
            let hit = KIND
                .hit()
                .param(param.to_string())
                .evidence(evidence(target, response.body()))
                .other(format!("The value {} returned the contents of a system file.", show(&payload)));
            attack.raise(hit, &response);
            return;
        }
    }
}

fn evidence(target: Target, body: &str) -> String {
    match target {
        Target::Passwd => PASSWD.find(body).map_or_else(|| "root:".into(), |m| m.as_str().to_string()),
        Target::WinIni => WIN_INI.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, scan_one};
    use super::*;

    #[test]
    fn reading_etc_passwd_through_a_parameter_is_path_traversal() {
        let site = Site::serve(|request| {
            let line = request.lines().next().unwrap_or("").to_string();
            let body = if line.contains("passwd") { "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1::/usr/sbin:/usr/sbin/nologin" } else { "<p>a page</p>" };
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        let found = scan_one(&site, &RULE, &format!("GET /download?file=report.txt HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "Path Traversal");
    }

    #[test]
    fn a_page_that_never_serves_a_system_file_raises_nothing() {
        let site = Site::serve(|_| "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9\r\n\r\n<p>page</p>".replace("9", "11"));
        let found = scan_one(&site, &RULE, &format!("GET /download?file=report.txt HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "{found:?}");
    }
}
