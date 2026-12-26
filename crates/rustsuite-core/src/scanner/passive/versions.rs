//! Versions of PHP, Apache and nginx that a server tells of in its headers and that have known vulnerabilities.

use std::cell::OnceCell;
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::LazyLock;

use serde::Deserialize;

use super::Rule;
use crate::core::JavaPattern;
use crate::scanner::{Confidence, Exchange, Hit, Kind, Maturity, Severity};

pub static RULES: &[Rule] =
    &[Rule { id: 20020, name: "Server Side Technology Version with Known Vulnerabilities", maturity: Maturity::Release, check: |e, _, hits| scan(e, &KNOWN, hits) }];

struct Technology {
    name: &'static str,
    /// For a whole version, and for one without its last part.
    kinds: [Kind; 2],
    /// Said when a version is only presumed to be vulnerable.
    assumed: &'static str,
}

/// In the order in which they are raised, which is that of [`KNOWN`] too.
static TECHNOLOGIES: [Technology; 3] = [
    Technology {
        name: "PHP",
        kinds: kinds(
            ["20020-1", "20020-2"],
            ["PHP Version with Known Vulnerabilities", "PHP Version with Possible Known Vulnerabilities"],
            "Upgrade PHP to a supported version which includes fixes for the listed vulnerabilities. Also configure the server not to disclose the PHP version, e.g. by setting \"expose_php = Off\" in php.ini and suppressing version details in the \"Server\" header.",
            &["https://www.php.net/supported-versions.php", "https://github.com/php/php-src/security/advisories"],
        ),
        assumed: "The version disclosed is older than any version listed in the advisories, so it is assumed to be affected because older, end-of-life release branches rarely receive fixes.",
    },
    Technology {
        name: "Apache HTTP Server",
        kinds: kinds(
            ["20020-3", "20020-4"],
            ["Apache HTTP Server Version with Known Vulnerabilities", "Apache HTTP Server Version with Possible Known Vulnerabilities"],
            "Upgrade Apache HTTP Server to a supported version which includes fixes for the listed vulnerabilities. Also configure the server not to disclose its version, e.g. by setting \"ServerTokens Prod\" and \"ServerSignature Off\".",
            &["https://httpd.apache.org/security/vulnerabilities_24.html", "https://httpd.apache.org/security/"],
        ),
        assumed: "The Apache HTTP Server project lists the version disclosed as only possibly affected by the vulnerabilities listed, so they are not confirmed.",
    },
    Technology {
        name: "nginx",
        kinds: kinds(
            ["20020-5", "20020-6"],
            ["nginx Version with Known Vulnerabilities", "nginx Version with Possible Known Vulnerabilities"],
            "Upgrade nginx to a supported version which includes fixes for the listed vulnerabilities. Also configure the server not to disclose its version, e.g. by setting \"server_tokens off;\".",
            &["https://nginx.org/en/security_advisories.html", "https://nginx.org/en/CHANGES"],
        ),
        assumed: "The vulnerabilities listed only affect nginx on Windows, which the version disclosed does not rule out, so they are not confirmed.",
    },
];

const fn kinds(ids: [&'static str; 2], names: [&'static str; 2], solution: &'static str, references: &'static [&'static str]) -> [Kind; 2] {
    let whole = Kind {
        id: ids[0],
        name: names[0],
        risk: Severity::High,
        confidence: Confidence::Firm,
        description: "The server disclosed the version of a server side technology it is running via an HTTP response header, and that version is affected by known vulnerabilities. The version, header and vulnerabilities, listed by severity, are given below. See the references for the details of each.\nNote that some distributions backport security fixes without changing the version number, so check whether the fixes have actually been applied before reporting these as confirmed.",
        solution,
        references,
        // Dependency on a vulnerable third-party component.
        cwe: 1395,
        wasc: 13,
    };
    let partial = Kind {
        id: ids[1],
        name: names[1],
        risk: Severity::Low,
        confidence: Confidence::Tentative,
        description: "The server disclosed the version of a server side technology it is running via an HTTP response header, but only partially, e.g. the major and minor version without the patch level. Some releases with that partial version are affected by known vulnerabilities, but the version does not include enough information to be certain that the server is running one of them, so this finding has a low severity and is tentative. The version, header and the vulnerabilities which affect any release with that version, listed by severity, are given below. See the references for the details of each.\nNote that some distributions backport security fixes without changing the version number, so check whether the fixes have actually been applied before reporting these as confirmed.",
        ..whole
    };
    [whole, partial]
}

type Known = [LazyLock<Vec<Vulnerability>>; 3];

static KNOWN: Known = [
    LazyLock::new(|| load(include_str!("data/php-known-vulnerabilities.json"))),
    LazyLock::new(|| load(include_str!("data/apache-known-vulnerabilities.json"))),
    LazyLock::new(|| load(include_str!("data/nginx-known-vulnerabilities.json"))),
];

/// Of one response. No server has more, though one might send them.
const MAX_VERSIONS: usize = 50;

fn scan(e: &Exchange, known: &Known, hits: &mut Vec<Hit>) {
    let mut seen = HashSet::new();
    for d in disclosed(&e.response.header_lines()) {
        if seen.len() == MAX_VERSIONS {
            return;
        }
        if !seen.insert((d.technology, d.version)) {
            continue;
        }
        let affecting = affecting(&known[d.technology], d.version);
        if !affecting.is_empty() {
            hits.push(hit(&d, &affecting));
        }
    }
}

/// `affecting` has the worst first, each with whether it is only presumed.
fn hit(d: &Disclosed, affecting: &[(&Vulnerability, bool)]) -> Hit {
    let technology = &TECHNOLOGIES[d.technology];
    let whole = is_whole(d.version);
    let assumed = affecting.iter().all(|(_, assumed)| *assumed);
    let levels = [Severity::Critical, Severity::High, Severity::Medium, Severity::Low]
        .map(|level| (level, affecting.iter().filter(|(v, _)| v.severity == level).map(|(v, _)| v.id.as_str()).collect::<Vec<_>>()));

    let mut other = format!("The server disclosed that it is running {} version {} via the \"{}\" HTTP response header.", technology.name, d.version, d.header);
    if let Some(distribution) = d.distribution {
        _ = write!(
            other,
            "\n\nThe version is followed by \"{distribution}\", so this is probably a distribution package. Distributions usually backport security fixes without changing the version, so some or all of the vulnerabilities listed may already be fixed."
        );
    }
    let [critical, high, medium, low] = levels.each_ref().map(|(_, ids)| ids.len());
    _ = write!(other, "\n\n{} known vulnerabilities: {critical} critical, {high} high, {medium} medium, {low} low.", affecting.len());
    if assumed {
        other = other + "\n\n" + technology.assumed;
    }
    for (level, ids) in levels.iter().filter(|(_, ids)| !ids.is_empty()) {
        _ = write!(other, "\n\n{level:?}: {}", ids.join(", "));
    }

    let hit = technology.kinds[usize::from(!whole)].hit().evidence(d.evidence).other(other);
    if !whole {
        return hit;
    }
    // The scale of the risks ends at high.
    let risk = affecting[0].0.severity.max(Severity::High);
    Hit { risk, confidence: if assumed || d.distribution.is_some() { Confidence::Tentative } else { hit.confidence }, ..hit }
}

/// A version that the server told of.
#[derive(Debug, PartialEq)]
struct Disclosed<'h> {
    /// Which of [`TECHNOLOGIES`].
    technology: usize,
    header: &'h str,
    version: &'h str,
    /// As in `PHP/8.1.2`.
    evidence: &'h str,
    /// Who seems to have packaged it. They fix weaknesses without a change of the version.
    distribution: Option<&'h str>,
}

/// By technology, then in the order of the headers. The names only count as a whole, not as the end of `mod_php/7.4`.
fn disclosed(headers: &[String]) -> Vec<Disclosed<'_>> {
    static VERSION: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?:^|[^0-9A-Za-z_-])((?i:(PHP)|(Apache)|(nginx))/([0-9]{1,6}(?:\.[0-9]{1,6}){0,2}))").expect("static pattern"));
    let mut all = Vec::new();
    for line in headers {
        let Some((header, value)) = line.split_once(':') else { continue };
        let anywhere = OnceCell::new();
        for c in VERSION.captures_iter(value) {
            let (Some(evidence), Some(version), Some(technology)) = (c.get(1), c.get(5), (2..5).position(|group| c.get(group).is_some())) else { continue };
            let after = packaged(&value[evidence.end()..]);
            all.push(Disclosed {
                technology,
                header: header.trim(),
                version: version.as_str(),
                evidence: evidence.as_str(),
                distribution: after.or_else(|| *anywhere.get_or_init(|| COMMENT.find_iter(value).find_map(|c| distribution(c.as_str())))),
            });
        }
    }
    all.sort_by_key(|d| d.technology);
    all
}

/// In brackets, as in `Apache/2.4.58 (Ubuntu)`.
static COMMENT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\([^()]{1,60}\)").expect("static pattern"));

/// The distribution named right after a version, or the end of the name of its package, as in `PHP/7.4.3-4ubuntu2.19`.
fn packaged(after: &str) -> Option<&str> {
    static NEXT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^(?-u:\s)*\([^()]{1,60}\)").expect("static pattern"));
    static SUFFIX: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^-[0-9A-Za-z_.+~]{1,40}").expect("static pattern"));
    static PACKAGE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?i)ubuntu|deb|el[0-9]|fc[0-9]|mga|suse|alpine").expect("static pattern"));
    let named = NEXT.find(after).and_then(|c| distribution(c.as_str()));
    named.or_else(|| SUFFIX.find(after).map(|s| s.as_str()).filter(|s| PACKAGE.is_match(s)))
}

fn distribution(comment: &str) -> Option<&str> {
    static NAMES: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        JavaPattern::compile(
            r"\b(?:Debian|Ubuntu|Raspbian|Red ?Hat|RHEL|CentOS|Fedora|Rocky|Alma(?:Linux)?|Oracle|SUSE|openSUSE|SLES|Amazon|Gentoo|Mageia|Mint|FreeBSD|OpenBSD|NetBSD)\b",
            JavaPattern::CASE_INSENSITIVE,
        )
        .expect("static pattern")
    });
    NAMES.find(comment).ok()?.map(|m| m.as_str())
}

struct Vulnerability {
    /// Its CVE, or what another list calls it.
    id: String,
    severity: Severity,
    affected: Vec<Range>,
}

/// The parts of a version, without the zeros at its end, so that they compare as versions do: 8.1 is 8.1.0.
type Version = Vec<u64>;

/// From `introduced` up to, not including, `fixed`, or on without end.
struct Range {
    introduced: Version,
    fixed: Option<Version>,
    /// The advisory does not say so outright.
    assumed: bool,
}

impl Vulnerability {
    /// Whether it is only presumed to be in `version`, or in some release that starts with it if it is not whole.
    /// `None` for one that does not have it.
    fn affects(&self, version: &str) -> Option<bool> {
        let from = parts(version)?;
        let mut to = from.clone();
        if is_whole(version) {
            // What follows it at once.
            to.push(0);
        } else {
            *to.last_mut()? += 1;
        }
        let from = trimmed(from);
        self.affected.iter().filter(|r| r.introduced < to && r.fixed.as_ref().is_none_or(|fixed| *fixed > from)).map(|r| r.assumed).min()
    }
}

/// The worst first, then by their names, each with whether it is only presumed.
fn affecting<'k>(known: &'k [Vulnerability], version: &str) -> Vec<(&'k Vulnerability, bool)> {
    let mut all: Vec<_> = known.iter().filter_map(|v| Some((v, v.affects(version)?))).collect();
    all.sort_by_key(|(v, _)| (v.severity, &v.id));
    all
}

/// `8.1.2` rather than `8.1`.
fn is_whole(version: &str) -> bool {
    version.split('.').count() >= 3
}

/// `None` for what is no version.
fn parts(version: &str) -> Option<Version> {
    version.split('.').map(|part| part.parse().ok().filter(|_| part.len() <= 18 && part.bytes().all(|b| b.is_ascii_digit()))).collect()
}

fn trimmed(mut version: Version) -> Version {
    while version.last() == Some(&0) {
        version.pop();
    }
    version
}

/// Those of a list whose versions make sense. None when it is no list.
fn load(json: &str) -> Vec<Vulnerability> {
    #[derive(Default, Deserialize)]
    struct List {
        #[serde(default)]
        vulnerabilities: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        cve: Option<String>,
        severity: Option<String>,
        affected: Option<Vec<Affected>>,
    }
    #[derive(Deserialize)]
    struct Affected {
        introduced: Option<String>,
        fixed: Option<String>,
        #[serde(default)]
        assumed: bool,
    }
    let range = |a: Affected| {
        let introduced = trimmed(parts(&a.introduced?)?);
        let fixed = match a.fixed {
            Some(fixed) => Some(trimmed(parts(&fixed)?)),
            None => None,
        };
        fixed.as_ref().is_none_or(|fixed| *fixed > introduced).then_some(Range { introduced, fixed, assumed: a.assumed })
    };
    let list: List = serde_json::from_str(json).unwrap_or_default();
    let vulnerability = |e: Entry| {
        let severity = match e.severity.unwrap_or_default().trim().to_lowercase().as_str() {
            "critical" => Severity::Critical,
            "high" => Severity::High,
            "medium" => Severity::Medium,
            _ => Severity::Low,
        };
        Some(Vulnerability { id: e.cve?, severity, affected: e.affected?.into_iter().map(range).collect::<Option<_>>()? })
    };
    list.vulnerabilities.into_iter().filter_map(vulnerability).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing::{exchange, hits};

    static TEST: Known = [
        LazyLock::new(|| {
            load(
                r#"{ "vulnerabilities": [
                    { "cve": "CVE-2024-0001", "severity": "medium", "affected": [{ "introduced": "8.1.0", "fixed": "8.1.5" }] },
                    { "cve": "CVE-2024-0002", "severity": "critical", "affected": [{ "introduced": "0", "fixed": "8.1.3", "assumed": true }, { "introduced": "8.2.0", "fixed": "8.2.9" }] },
                    { "cve": "CVE-2024-0003", "severity": "low", "affected": [{ "introduced": "0", "fixed": "8.0.30", "assumed": true }] }
                ] }"#,
            )
        }),
        LazyLock::new(|| {
            load(
                r#"{ "vulnerabilities": [
                    { "cve": "CVE-2021-0001", "severity": "critical", "affected": [{ "introduced": "2.4.49", "fixed": "2.4.50" }] },
                    { "cve": "CVE-2021-0002", "severity": "low", "affected": [{ "introduced": "2.4.0", "fixed": "2.4.52" }] },
                    { "cve": "CVE-2021-0003", "severity": "medium", "affected": [{ "introduced": "2.2.0", "fixed": "2.2.35", "assumed": true }] }
                ] }"#,
            )
        }),
        LazyLock::new(|| {
            load(
                r#"{ "vulnerabilities": [
                    { "cve": "CVE-2022-0001", "severity": "high", "affected": [{ "introduced": "1.1.3", "fixed": "1.22.1" }, { "introduced": "1.23.0", "fixed": "1.23.2" }] },
                    { "cve": "CORE-2010-0121", "severity": "high", "affected": [{ "introduced": "0.7.52", "fixed": "0.8.33", "assumed": true }] }
                ] }"#,
            )
        }),
    ];

    fn response(headers: &str) -> Exchange {
        exchange("GET http://www.example.com/ HTTP/1.1\n\n", &format!("HTTP/1.1 200 OK\n{headers}\nContent-Type: text/html\n\n"))
    }

    fn scan_test(headers: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        scan(&response(headers), &TEST, &mut hits);
        hits
    }

    #[test]
    fn versions_are_read_from_the_headers() {
        let (php, apache, nginx) = (0, 1, 2);
        for (line, technology, version, evidence, distribution) in [
            ("X-Powered-By: PHP/8.2.12", php, "8.2.12", "PHP/8.2.12", None),
            ("X-Powered-By: PHP/7.4", php, "7.4", "PHP/7.4", None),
            ("X-Powered-By: PHP/8", php, "8", "PHP/8", None),
            ("X-Powered-By: php/5.6.40", php, "5.6.40", "php/5.6.40", None),
            ("X-Powered-By: PHP/7.4.3-4ubuntu2.19", php, "7.4.3", "PHP/7.4.3", Some("-4ubuntu2.19")),
            ("X-Powered-By: PHP/5.4.45-0+deb7u14", php, "5.4.45", "PHP/5.4.45", Some("-0+deb7u14")),
            ("X-Powered-By: PHP/8.1.2-1~bookworm", php, "8.1.2", "PHP/8.1.2", None),
            ("Server: Apache/2.4.41 (Ubuntu) PHP/7.4.3", php, "7.4.3", "PHP/7.4.3", Some("Ubuntu")),
            ("Server: Apache/2.2.15 (CentOS) PHP/5.3.3 mod_ssl/2.2.15 OpenSSL/1.0.1e", php, "5.3.3", "PHP/5.3.3", Some("CentOS")),
            ("X-Powered-By: PHP/8.1.2 ZendServer/2021.0", php, "8.1.2", "PHP/8.1.2", None),
            ("X-Powered-By: PHP/8.0.30 PleskLin", php, "8.0.30", "PHP/8.0.30", None),
            ("X-Powered-By: PHP/8.3.0, ASP.NET", php, "8.3.0", "PHP/8.3.0", None),
            ("Server: Apache/2.4.58 (Ubuntu)", apache, "2.4.58", "Apache/2.4.58", Some("Ubuntu")),
            ("Server: Apache/2.4.41 (Unix) OpenSSL/1.1.1f", apache, "2.4.41", "Apache/2.4.41", None),
            ("Server: Apache/2.4.6 (Red Hat Enterprise Linux) OpenSSL/1.0.2k-fips", apache, "2.4.6", "Apache/2.4.6", Some("Red Hat")),
            ("Server: Apache/2.2.15 (CentOS) PHP/5.3.3", apache, "2.2.15", "Apache/2.2.15", Some("CentOS")),
            ("Server: Apache/2.4.57 (Debian)", apache, "2.4.57", "Apache/2.4.57", Some("Debian")),
            ("Server: Apache/2.4.52 (Win64) OpenSSL/1.1.1m", apache, "2.4.52", "Apache/2.4.52", None),
            ("Server: Apache/2.4.33 (Linux/SUSE)", apache, "2.4.33", "Apache/2.4.33", Some("SUSE")),
            ("Server: Apache/2.4", apache, "2.4", "Apache/2.4", None),
            ("Server: Apache/2", apache, "2", "Apache/2", None),
            ("Server: apache/2.4.1", apache, "2.4.1", "apache/2.4.1", None),
            ("Server: nginx/1.24.0", nginx, "1.24.0", "nginx/1.24.0", None),
            ("Server: nginx/1.18.0 (Ubuntu)", nginx, "1.18.0", "nginx/1.18.0", Some("Ubuntu")),
            ("Server: NGINX/1.25.3", nginx, "1.25.3", "NGINX/1.25.3", None),
            ("Server: nginx/1.25", nginx, "1.25", "nginx/1.25", None),
            ("Server: nginx/1", nginx, "1", "nginx/1", None),
        ] {
            let headers = [line.to_string()];
            let found: Vec<_> = disclosed(&headers).into_iter().filter(|d| d.technology == technology).collect();
            let expected = Disclosed { technology, header: line.split(':').next().unwrap(), version, evidence, distribution };
            assert_eq!(found, [expected], "{line}");
        }
        let several = ["Server: Apache/2.4.41 PHP/7.4.3", "X-Powered-By: PHP/7.4.3", "X-Powered-By: PHP/8.1.0"].map(String::from);
        let several: Vec<_> = disclosed(&several).iter().map(|d| format!("{} {}", d.header, d.version)).collect();
        assert_eq!(several, ["Server 7.4.3", "X-Powered-By 7.4.3", "X-Powered-By 8.1.0", "Server 2.4.41"]);
    }

    #[test]
    fn other_products_and_bare_names_are_no_versions() {
        for line in [
            "X-Powered-By: ASP.NET",
            "X-Powered-By: Express",
            "X-Powered-By: PHP",
            "X-Powered-By: PHP/",
            "X-Powered-By: PHP/dev",
            "X-Powered-By: Some-PHP/1.0",
            "X-Powered-By: PHPUnit/9.5",
            "Set-Cookie: PHPSESSID=abc123; path=/",
            "X-Powered-By: Zend Framework/3.0 Smarty/4.3.0",
            "Server: Apache",
            "Server: Apache-Coyote/1.1",
            "Server: Apache Tomcat/9.0.1",
            "Server: mod_apache/2.4.1",
            "Server: nginx",
            "Server: openresty/1.21.4.1",
            "Server: nginx-ingress/1.0.0",
            "Server: mod_nginx/1.0.0",
        ] {
            assert_eq!(disclosed(&[line.to_string()]), [], "{line}");
        }
    }

    #[test]
    fn a_vulnerable_version_is_raised_with_its_worst_risk() {
        use Confidence::{Firm, Tentative};
        use Severity::{High, Low, Medium};
        for (headers, expected) in [
            ("Server: nginx/1.20.0", vec![("20020-5", High, Firm, "nginx/1.20.0", "High: CVE-2022-0001")]),
            ("Server: nginx/1.22.1", vec![]),
            ("Server: nginx/1.22.9", vec![]),
            ("Server: nginx/1.23.2", vec![]),
            ("Server: nginx/1.24.0", vec![]),
            ("Server: nginx/0.8.10", vec![("20020-5", High, Tentative, "nginx/0.8.10", "High: CORE-2010-0121")]),
            ("Server: nginx/1.23", vec![("20020-6", Low, Tentative, "nginx/1.23", "High: CVE-2022-0001")]),
            ("Server: Apache/2.4.49 (Unix) OpenSSL/3.0", vec![("20020-3", High, Firm, "Apache/2.4.49", "Critical: CVE-2021-0001\n\nLow: CVE-2021-0002")]),
            ("Server: Apache/2.4.49 (Ubuntu)", vec![("20020-3", High, Tentative, "Apache/2.4.49", "Critical: CVE-2021-0001\n\nLow: CVE-2021-0002")]),
            ("Server: Apache/2.2.34", vec![("20020-3", Medium, Tentative, "Apache/2.2.34", "Medium: CVE-2021-0003")]),
            ("Server: Apache/2.4", vec![("20020-4", Low, Tentative, "Apache/2.4", "Critical: CVE-2021-0001\n\nLow: CVE-2021-0002")]),
            ("Server: Apache/2", vec![("20020-4", Low, Tentative, "Apache/2", "Critical: CVE-2021-0001\n\nMedium: CVE-2021-0003\n\nLow: CVE-2021-0002")]),
            ("Server: Apache/2.4.51", vec![("20020-3", Low, Firm, "Apache/2.4.51", "Low: CVE-2021-0002")]),
            ("Server: Apache/3", vec![]),
            ("Server: Apache/2.5", vec![]),
            ("Server: Apache/2.4.52", vec![]),
            (
                "Server: Apache/2.4.49 PHP/8.1.2",
                vec![
                    ("20020-1", High, Firm, "PHP/8.1.2", "Critical: CVE-2024-0002\n\nMedium: CVE-2024-0001"),
                    ("20020-3", High, Firm, "Apache/2.4.49", "Critical: CVE-2021-0001\n\nLow: CVE-2021-0002"),
                ],
            ),
            ("X-Powered-By: PHP/8.1.2-4ubuntu2.19", vec![("20020-1", High, Tentative, "PHP/8.1.2", "Critical: CVE-2024-0002\n\nMedium: CVE-2024-0001")]),
            ("X-Powered-By: PHP/8.1.4", vec![("20020-1", Medium, Firm, "PHP/8.1.4", "Medium: CVE-2024-0001")]),
            ("X-Powered-By: PHP/5.6.40", vec![("20020-1", High, Tentative, "PHP/5.6.40", "Critical: CVE-2024-0002\n\nLow: CVE-2024-0003")]),
            ("X-Powered-By: PHP/8.1", vec![("20020-2", Low, Tentative, "PHP/8.1", "Critical: CVE-2024-0002\n\nMedium: CVE-2024-0001")]),
            ("X-Powered-By: PHP/8", vec![("20020-2", Low, Tentative, "PHP/8", "Critical: CVE-2024-0002\n\nMedium: CVE-2024-0001\n\nLow: CVE-2024-0003")]),
            ("X-Powered-By: PHP/99999999999999999999.1.1 PHP/999999.999999.999999", vec![]),
            ("X-Powered-By: PHP/8.3.0", vec![]),
            ("X-Powered-By: ASP.NET", vec![]),
            // Each version once.
            ("X-Powered-By: PHP/8.1.4\nServer: PHP/8.1.4", vec![("20020-1", Medium, Firm, "PHP/8.1.4", "Medium: CVE-2024-0001")]),
        ] {
            let found = scan_test(headers);
            let found: Vec<_> = found.iter().map(|h| (h.kind.id, h.risk, h.confidence, h.evidence.as_str(), h.other.splitn(3, "\n\n").last().unwrap())).collect();
            assert_eq!(found.len(), expected.len(), "{headers}");
            for (found, expected) in found.iter().zip(expected) {
                assert_eq!((found.0, found.1, found.2, found.3), (expected.0, expected.1, expected.2, expected.3), "{headers}");
                assert!(found.4.ends_with(expected.4), "{headers}: {}", found.4);
            }
        }
    }

    #[test]
    fn the_note_lists_what_is_known() {
        let disclosed =
            |name: &str, version: &str, header: &str| format!("The server disclosed that it is running {name} version {version} via the \"{header}\" HTTP response header.\n\n");
        for (headers, expected) in [
            (
                "X-Powered-By: PHP/8.1.2",
                disclosed("PHP", "8.1.2", "X-Powered-By") + "2 known vulnerabilities: 1 critical, 0 high, 1 medium, 0 low.\n\nCritical: CVE-2024-0002\n\nMedium: CVE-2024-0001",
            ),
            (
                "X-Powered-By: PHP/8.1",
                disclosed("PHP", "8.1", "X-Powered-By") + "2 known vulnerabilities: 1 critical, 0 high, 1 medium, 0 low.\n\nCritical: CVE-2024-0002\n\nMedium: CVE-2024-0001",
            ),
            (
                "Server: Apache/2.4.49 (Unix) OpenSSL/3.0",
                disclosed("Apache HTTP Server", "2.4.49", "Server")
                    + "2 known vulnerabilities: 1 critical, 0 high, 0 medium, 1 low.\n\nCritical: CVE-2021-0001\n\nLow: CVE-2021-0002",
            ),
            (
                "Server: Apache/2.4.49 (Ubuntu)",
                disclosed("Apache HTTP Server", "2.4.49", "Server")
                    + "The version is followed by \"Ubuntu\", so this is probably a distribution package. Distributions usually backport security fixes without changing the version, so some or all of the vulnerabilities listed may already be fixed.\n\n\
                       2 known vulnerabilities: 1 critical, 0 high, 0 medium, 1 low.\n\nCritical: CVE-2021-0001\n\nLow: CVE-2021-0002",
            ),
            (
                "Server: Apache/2.2.34",
                disclosed("Apache HTTP Server", "2.2.34", "Server")
                    + "1 known vulnerabilities: 0 critical, 0 high, 1 medium, 0 low.\n\nThe Apache HTTP Server project lists the version disclosed as only possibly affected by the vulnerabilities listed, so they are not confirmed.\n\nMedium: CVE-2021-0003",
            ),
            (
                "X-Powered-By: PHP/5.6.40",
                disclosed("PHP", "5.6.40", "X-Powered-By")
                    + "2 known vulnerabilities: 1 critical, 0 high, 0 medium, 1 low.\n\nThe version disclosed is older than any version listed in the advisories, so it is assumed to be affected because older, end-of-life release branches rarely receive fixes.\n\nCritical: CVE-2024-0002\n\nLow: CVE-2024-0003",
            ),
        ] {
            assert_eq!(scan_test(headers)[0].other, expected, "{headers}");
        }
        assert!(scan_test("X-Powered-By: PHP/8.1.2-4ubuntu2.19")[0].other.contains("The version is followed by \"-4ubuntu2.19\""));
        let same = load(
            r#"{ "vulnerabilities": [
            { "cve": "CVE-2024-0011", "severity": "high", "affected": [{ "introduced": "8.1.0", "fixed": "8.1.5" }] },
            { "cve": "CVE-2024-0010", "severity": "high", "affected": [{ "introduced": "8.1.0", "fixed": "8.1.5" }] },
            { "cve": "CVE-2024-0012", "severity": "low", "affected": [{ "introduced": "8.1.0", "fixed": "8.1.5" }] } ] }"#,
        );
        let d = Disclosed { technology: 0, header: "X-Powered-By", version: "8.1.2", evidence: "PHP/8.1.2", distribution: None };
        assert_eq!(
            hit(&d, &affecting(&same, "8.1.2")).other,
            disclosed("PHP", "8.1.2", "X-Powered-By") + "3 known vulnerabilities: 0 critical, 2 high, 0 medium, 1 low.\n\nHigh: CVE-2024-0010, CVE-2024-0011\n\nLow: CVE-2024-0012"
        );
    }

    #[test]
    fn a_version_is_affected_from_the_first_to_before_the_fixed() {
        for (introduced, fixed, version, expected) in [
            ("8.1.0", "8.1.5", "8.1.0", true),
            ("8.1.0", "8.1.5", "8.1.4", true),
            ("8.1.0", "8.1.5", "8.1.5", false),
            ("8.1.0", "8.1.5", "8.0.30", false),
            ("8.1.0", "", "8.1.5", true),
            ("8.1.0", "", "9.0.0", true),
            ("8.1.0", "", "8.0.9", false),
            ("8", "8.1", "8.0.0", true),
            ("8", "8.1", "8.1.0", false),
            ("8.1.2", "8.1.10", "8.1.9", true),
            ("9.9.9", "10.0", "9.10.0", true),
            ("8.1.2", "8.1.3", "8.1.2.3", true),
            // One that is not whole stands for all that start with it.
            ("8.1.0", "8.1.5", "8.1", true),
            ("8.1.3", "8.1.5", "8.1", true),
            ("8.0.0", "8.1.1", "8.1", true),
            ("8.0.0", "8.1.0", "8.1", false),
            ("8.2.0", "8.2.9", "8.1", false),
            ("8.2.0", "8.2.9", "8", true),
            ("8.2.0", "", "8.1", false),
            ("8.0.0", "", "8.1", true),
            ("0", "8.0.30", "8.1", false),
            ("0", "8.0.30", "8", true),
            ("2.10.0", "2.10.1", "2.9", false),
        ] {
            let fixed_json = if fixed.is_empty() { "null".into() } else { format!("\"{fixed}\"") };
            let known = load(&format!(r#"{{ "vulnerabilities": [{{ "cve": "CVE-1", "affected": [{{ "introduced": "{introduced}", "fixed": {fixed_json} }}] }}] }}"#));
            assert_eq!(known[0].affects(version).is_some(), expected, "{introduced} {fixed} {version}");
        }
        let known = load(
            r#"{ "vulnerabilities": [{ "cve": "CVE-1", "affected": [{ "introduced": "0", "fixed": "8.1.3", "assumed": true }, { "introduced": "8.2.0", "fixed": "8.2.9" }] }] }"#,
        );
        assert_eq!(["8", "8.1", "8.3", "8.1.2", "8.2.0"].map(|v| known[0].affects(v)), [Some(false), Some(true), None, Some(true), Some(false)]);
        let known = load(
            r#"{ "vulnerabilities": [{ "cve": "CVE-1", "affected": [
                { "introduced": "0", "fixed": "8.1.29", "assumed": true }, { "introduced": "8.2.0", "fixed": "8.2.20" }, { "introduced": "8.3.0", "fixed": "8.3.8" }] }] }"#,
        );
        assert_eq!(["8.1.29", "8.2.20", "8.3.8", "8.4.0", "8.1.28", "5.6.40"].map(|v| affecting(&known, v).len()), [0, 0, 0, 0, 1, 1]);
        assert_eq!(["8.1.2", "8.1.0", "8.1", "8", "8.1.2.3"].map(is_whole), [true, true, false, false, true]);
    }

    #[test]
    fn a_list_is_read_without_what_makes_no_sense() {
        use Severity::{Critical, High, Low, Medium};
        assert!(load("{ not json").is_empty() && load("{}").is_empty());
        let known = load(
            r#"{ "_comment": "ignored", "schemaVersion": 1, "vulnerabilities": [
                { "cve": "CVE-2024-0001", "affected": [{ "introduced": "7.3.x", "fixed": "7.3.11" }] },
                { "cve": "CVE-2024-0002", "affected": [{ "introduced": "8.1.0", "fixed": "8.1." }] },
                { "cve": "CVE-2024-0003", "affected": [{ "introduced": "99999999999999999999", "fixed": null }] },
                { "affected": [{ "introduced": "1.0", "fixed": null }] },
                { "cve": "CVE-2024-0004" },
                { "cve": "CVE-2001-1342", "affected": [{ "introduced": "1.3.20", "fixed": "1.3.20" }] },
                { "cve": "CVE-2024-0005", "cvss": 7.5, "extra": true, "affected": [{ "introduced": "8.1.0", "fixed": "8.1.5", "note": "x" }] },
                { "cve": "CVE-2001-0001", "severity": "low", "affected": [{ "introduced": "1.3.19", "fixed": "1.3.20" }] }
            ] }"#,
        );
        assert_eq!(known.iter().map(|v| (v.id.as_str(), v.severity)).collect::<Vec<_>>(), [("CVE-2024-0005", Low), ("CVE-2001-0001", Low)]);
        for (severity, expected) in [("critical", Critical), ("High", High), (" medium ", Medium), ("low", Low), ("moderate", Low), ("", Low)] {
            let known = load(&format!(r#"{{ "vulnerabilities": [{{ "cve": "CVE-1", "severity": "{severity}", "affected": [] }}] }}"#));
            assert_eq!(known[0].severity, expected, "{severity}");
        }
    }

    #[test]
    fn the_worst_is_listed_first() {
        let known = load(
            r#"{ "vulnerabilities": [
                { "cve": "CVE-2024-0002", "severity": "medium", "affected": [{ "introduced": "1.0", "fixed": "2.0" }] },
                { "cve": "CVE-2024-0001", "severity": "medium", "affected": [{ "introduced": "1.0", "fixed": null }] },
                { "cve": "CVE-2024-0005", "severity": "low", "affected": [{ "introduced": "1.0", "fixed": null }] },
                { "cve": "CVE-2024-0004", "severity": "critical", "affected": [{ "introduced": "1.0", "fixed": null }] },
                { "cve": "CVE-2024-0006", "severity": "high", "affected": [{ "introduced": "1.0", "fixed": null }] },
                { "cve": "CVE-2024-0003", "severity": "critical", "affected": [{ "introduced": "3.0", "fixed": null }] }
            ] }"#,
        );
        let ids: Vec<_> = affecting(&known, "1.5").iter().map(|(v, _)| v.id.as_str()).collect();
        assert_eq!(ids, ["CVE-2024-0004", "CVE-2024-0006", "CVE-2024-0001", "CVE-2024-0002", "CVE-2024-0005"]);
    }

    #[test]
    fn the_lists_that_come_with_it_make_sense() {
        assert_eq!(KNOWN.each_ref().map(|known| known.len()), [95, 304, 77]);
        for v in KNOWN.iter().flat_map(|known| known.iter()) {
            assert!(!v.affected.is_empty(), "{}", v.id);
            let mut ranges: Vec<_> = v.affected.iter().collect();
            ranges.sort_by_key(|r| &r.introduced);
            assert!(ranges.windows(2).all(|two| two[0].fixed.as_ref().is_some_and(|fixed| *fixed <= two[1].introduced)), "{}", v.id);
        }
        assert!(KNOWN[0].iter().all(|v| v.id.starts_with("CVE-")));
        let ids: Vec<_> = affecting(&KNOWN[0], "7.3.10").iter().map(|(v, _)| v.id.as_str()).collect();
        assert!(ids.contains(&"CVE-2019-11043") && ids.contains(&"CVE-2024-4577"), "{ids:?}");
        let found = hits(&RULES[0], "GET / HTTP/1.1\n\n", "HTTP/1.1 404 Not Found\nserver: Apache/2.4.49\n\n");
        assert_eq!((found.len(), found[0].kind.id, found[0].risk), (1, "20020-3", Severity::High));
        assert!(found[0].other.contains("via the \"server\" HTTP response header.") && found[0].other.contains("Critical: CVE-2021-41773"), "{}", found[0].other);
    }

    #[test]
    fn a_header_full_of_versions_takes_no_time() {
        // Under a long name, which is not to be kept with each of them.
        let versions: String = (0..100_000).map(|i| format!("PHP/5.{i}(a) ")).collect();
        let started = std::time::Instant::now();
        assert_eq!(scan_test(&format!("{}: {versions}", "Server".repeat(20_000))).len(), MAX_VERSIONS);
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }
}
