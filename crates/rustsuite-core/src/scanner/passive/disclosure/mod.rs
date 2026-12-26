//! Rules on what a site gives away: what it runs on and where, what its errors, comments and redirects say, and what goes
//! along in its URLs.

mod comments;
mod errors;
mod kinds;
mod urls;

use std::sync::LazyLock;

use fancy_regex::Regex;
use memchr::memmem;

use super::Rule;
use crate::core::JavaPattern;
use crate::scanner::{Exchange, Hit, Maturity, Threshold};
use kinds::*;

pub static RULES: &[Rule] = &[
    Rule { id: 2, name: "Private IP Disclosure", maturity: Maturity::Release, check: private_address },
    Rule { id: 3, name: "Session ID in URL Rewrite", maturity: Maturity::Release, check: urls::session_id },
    Rule { id: 10009, name: "In Page Banner Information Leak", maturity: Maturity::Release, check: banner },
    Rule { id: 10023, name: "Information Disclosure - Debug Error Messages", maturity: Maturity::Release, check: errors::debug_error },
    Rule { id: 10024, name: "Information Disclosure - Sensitive Information in URL", maturity: Maturity::Release, check: urls::sensitive_url },
    Rule { id: 10025, name: "Information Disclosure - Sensitive Information in HTTP Referrer Header", maturity: Maturity::Release, check: urls::sensitive_referrer },
    Rule { id: 10027, name: "Information Disclosure - Suspicious Comments", maturity: Maturity::Release, check: comments::suspicious_comments },
    Rule { id: 10033, name: "Directory Browsing", maturity: Maturity::Release, check: directory_browsing },
    Rule { id: 10044, name: "Big Redirect Detected (Potential Sensitive Information Leak)", maturity: Maturity::Release, check: big_redirect },
    Rule { id: 90022, name: "Application Error Disclosure", maturity: Maturity::Release, check: errors::application_error },
    Rule { id: 110009, name: "Full Path Disclosure", maturity: Maturity::Alpha, check: full_path },
];

fn pattern(re: &str, flags: u32) -> Regex {
    JavaPattern::compile(re, flags).expect("static pattern")
}

fn first<'t>(re: &Regex, text: &'t str) -> Option<&'t str> {
    re.find(text).ok().flatten().map(|m| m.as_str())
}

/// The first of `words`, which are in lower case, that is in `text` in any case, as it is there.
fn first_word<'t>(text: &'t str, words: &[&str]) -> Option<&'t str> {
    let lower = text.to_ascii_lowercase();
    words.iter().find_map(|word| memmem::find(lower.as_bytes(), word.as_bytes()).and_then(|at| text.get(at..at + word.len())))
}

/// An address, or the `ip-10-0-0-1` that Amazon names a machine, and its port. What must not be around it is not in here:
/// `fancy_regex` would give up on a large page.
static ADDRESS: LazyLock<regex::Regex> = LazyLock::new(|| {
    const OCTET: &str = "(?:25[0-5]|2[0-4][0-9]|[01]?[0-9]{1,2})";
    let dotted = format!(r"10\.(?:{OCTET}\.){{2}}{OCTET}|172\.(?:3[01]|2[0-9]|1[6-9])\.{OCTET}\.{OCTET}|192\.168\.{OCTET}\.{OCTET}");
    let dashed = dotted.replace(r"\.", "-");
    let port = "0|[1-9][0-9]{0,3}|[1-5][0-9]{4}|6[0-4][0-9]{3}|65(?:[0-4][0-9]{2}|5[0-2][0-9]|53[0-5])";
    regex::Regex::new(&format!(r"(?-u)\b(?:{dotted}|ip-(?:{dashed}))\b(?::(?:{port})\b)?")).expect("static pattern")
});

fn private_address(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if !e.is_text() {
        return;
    }
    let body = e.body();
    let (mut all, mut evidence, mut from) = (String::new(), None, 0);
    while let Some(found) = ADDRESS.find_at(body, from) {
        let whole = found.as_str();
        let address = whole.split_once(':').map_or(whole, |(address, _)| address);
        let (start, end) = (found.start(), found.start() + address.len());
        // Part of a longer row of numbers. One in `ip-10-` may go on with dashes, as in ZAP.
        let separator = if address.starts_with("ip-1") && !address.starts_with("ip-10") { b'-' } else { b'.' };
        let goes_on = matches!(body.as_bytes()[end..], [s, d, ..] if s == separator && d.is_ascii_digit());
        let goes_before = !address.starts_with("ip") && matches!(body.as_bytes()[..start], [.., d, b'.'] if d.is_ascii_digit());
        if goes_on || goes_before {
            from = start + 1;
            continue;
        }
        from = found.end();
        if threshold == Threshold::Low || !address.eq_ignore_ascii_case(e.host()) {
            evidence.get_or_insert(whole);
            all.push_str(whole);
            all.push('\n');
        }
    }
    hits.extend(evidence.map(|first| PRIVATE_ADDRESS.hit().evidence(first).other(all)));
}

fn banner(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static BANNERS: LazyLock<[Regex; 5]> = LazyLock::new(|| {
        [r"Tomcat\/\d\.\d\.\d{1,2}", r"Apache\/\d\.\d\.\d{1,2}", r"nginx\/\d\.\d{1,2}\.\d{1,2}", r"Jetty:\/\/\d\.\d{1,2}", r"squid\/\d\.\d{1,2}"]
            .map(|re| pattern(re, JavaPattern::CASE_INSENSITIVE))
    });
    if e.status() >= 400 || threshold == Threshold::Low && e.is_success() {
        let found = BANNERS.iter().find_map(|re| first(re, e.body()));
        hits.extend(found.map(|banner| {
            BANNER
                .hit()
                .evidence(banner)
                .other("There is a chance that the highlight in the finding is on a value in the headers, versus the actual matched string in the response body.")
        }));
    }
}

fn directory_browsing(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static LISTINGS: LazyLock<[(Regex, &str); 2]> = LazyLock::new(|| {
        [("<title>Index of /[^<]+?</title>", "Apache 2"), (r#"<pre><A\s+HREF\s*=\s*"/[^>]*">\[To Parent Directory\]</A><br><br>"#, "Microsoft IIS")]
            .map(|(re, server)| (pattern(re, 0), server))
    });
    let found = LISTINGS.iter().find_map(|(re, server)| Some((first(re, e.body())?, server)));
    hits.extend(found.map(|(listing, server)| DIRECTORY_BROWSING.hit().evidence(listing).other(format!("Web server identified: {server}"))));
}

fn big_redirect(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    let location = e.header("Location").unwrap_or_default();
    if !e.is_redirect() || e.status() == 304 || location.is_empty() {
        return;
    }
    // The size is that of what was sent, packed or not.
    let (length, size) = (location.chars().count(), e.response.body().len());
    let predicted = length + 300;
    if size > predicted {
        hits.push(BIG_REDIRECT.hit().other(format!("Location header URI length: {length} [{location}].\nPredicted response size: {predicted}.\nResponse Body Length: {size}.")));
        return;
    }
    let links = e.body().to_ascii_lowercase().matches("href").count();
    if links > 1 {
        hits.push(REDIRECT_WITH_LINKS.hit().other(format!("The response contained {links} occurrences of \"HREF\".")));
    }
}

fn full_path(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    static PATH: LazyLock<Regex> = LazyLock::new(|| {
        let re = r"(?:/bin/|/usr/|/mnt/|/proc/|/sbin/|/dev/|/lib/|/tmp/|/opt/|/home/|/var/|/root/|/etc/|/Applications/|/Volumes/|/System/|/Users/|/Developer/|/Library/|[a-z]\:(\\Program Files\\|\\Users\\|\\Windows\\|\\ProgramData\\|\\Progra~1\\).*)";
        pattern(re, JavaPattern::CASE_INSENSITIVE)
    });
    if !e.is_success() {
        hits.extend(first(&PATH, e.body()).map(|path| FULL_PATH.hit().evidence(path)));
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use flate2::Compression;
    use flate2::read::GzEncoder;

    use super::*;
    use crate::core::{HttpMessage, HttpService};
    use crate::scanner::passive::testing::{hits, hits_at};
    use crate::scanner::{Confidence, Severity};

    fn rule(id: u32) -> &'static Rule {
        RULES.iter().find(|r| r.id == id).unwrap()
    }

    fn html(body: &str) -> String {
        format!("HTTP/1.1 200 OK\nContent-Type: text/html\n\n{body}")
    }

    /// The evidence and what else there is to say, for a page at `url`.
    fn addresses(threshold: Threshold, url: &str, body: &str) -> Vec<(String, String)> {
        let hits = hits_at(rule(2), threshold, &format!("GET {url} HTTP/1.1"), &html(body));
        assert!(hits.iter().all(|h| (h.kind.id, h.risk, h.confidence) == ("2", Severity::Low, Confidence::Firm)));
        hits.into_iter().map(|h| (h.evidence, h.other)).collect()
    }

    fn address(body: &str) -> Option<String> {
        let mut found = addresses(Threshold::Medium, "https://www.example.com/", body);
        assert!(found.len() < 2);
        found.pop().map(|(evidence, _)| evidence)
    }

    #[test]
    fn a_private_address_is_found_wherever_it_ends_and_starts() {
        for (body, evidence) in [
            ("foo-10.0.0.0-bar", "10.0.0.0"),
            ("hello?10.10.10.10@world", "10.10.10.10"),
            ("never{10.255.255.255}again", "10.255.255.255"),
            ("good(172.16.0.0)dog", "172.16.0.0"),
            ("happy<172.25.16.32>cat", "172.25.16.32"),
            ("bouncing{172.31.255.255}ball", "172.31.255.255"),
            ("crying[192.168.0.0]child", "192.168.0.0"),
            ("boyant@192.168.36.127$board", "192.168.36.127"),
            ("laughing#192.168.255.255!bird", "192.168.255.255"),
            (".10.0.0.0:.", "10.0.0.0"),
            ("apple.10.0.0.0:6553.jelly", "10.0.0.0:6553"),
            (" 10.0.0.0 ", "10.0.0.0"),
            ("/10.0.0.0.", "10.0.0.0"),
            (";10.0.0.0,", "10.0.0.0"),
            ("\n10.0.0.0\t", "10.0.0.0"),
            ("10.0.0.0:bla", "10.0.0.0"),
            ("10.0.0.0:128", "10.0.0.0:128"),
            ("ip-10.0.00.000:", "10.0.00.000"),
            ("IP-10.0.0.0", "10.0.0.0"),
            ("ip-10-0-0-0", "ip-10-0-0-0"),
            ("ip-10-10-10-10", "ip-10-10-10-10"),
            ("ip-10-255-255-255", "ip-10-255-255-255"),
            ("ip-172-16-0-0", "ip-172-16-0-0"),
            ("ip-172-25-16-32", "ip-172-25-16-32"),
            ("ip-172-31-255-255", "ip-172-31-255-255"),
            ("ip-192-168-0-0", "ip-192-168-0-0"),
            ("ip-192-168-36-127", "ip-192-168-36-127"),
            ("ip-192-168-255-255", "ip-192-168-255-255"),
            ("ip-10-0-0-0:", "ip-10-0-0-0"),
            ("ip-10-0-0-0:6553", "ip-10-0-0-0:6553"),
            (" ip-10-0-0-0 ", "ip-10-0-0-0"),
            ("/ip-10-0-0-0-", "ip-10-0-0-0"),
            (";ip-10-0-0-0,", "ip-10-0-0-0"),
            ("\nip-10-0-0-0\t", "ip-10-0-0-0"),
            ("ip-10-0-0-0:bla", "ip-10-0-0-0"),
            ("15-ip-10-0-0-0-12-27", "ip-10-0-0-0"),
            ("255:ip-10-0-0-0:6555", "ip-10-0-0-0:6555"),
            ("/ip-10-01-07-17.jpg", "ip-10-01-07-17"),
        ] {
            assert_eq!(address(body).as_deref(), Some(evidence), "{body}");
        }
    }

    #[test]
    fn a_port_is_part_of_an_address_when_there_is_such_a_port() {
        let ports = "0 1 6 9 10 25 99 100 443 999 1000 8080 9999 10000 16443 19999 20000 24128 29999 30000 35097 39999 40000 41962 49999 50000 56481 59999 61000 61443 \
            61999 62000 62128 62999 63000 63097 63999 64000 64962 64999 65000 65010 65029 65100 65210 65329 65400 65410 65499 65500 65510 65518 65520 65529 65535";
        for host in ["10.0.0.0", "ip-10-0-0-0"] {
            for port in ports.split_whitespace() {
                let whole = format!("{host}:{port}");
                assert_eq!(address(&whole), Some(whole));
            }
            for port in ["65536", "78736", "99999", "4A3", "600000", "649999", "64999A"] {
                assert_eq!(address(&format!("{host}:{port}")).as_deref(), Some(host), "{port}");
            }
        }
    }

    #[test]
    fn what_is_not_private_or_no_address_is_not_found() {
        for body in [
            "9.255.255.255",
            "11.0.0.0",
            "172.15.255.255",
            "172.32.0.0",
            "192.167.255.255",
            "192.169.0.0",
            "8.8.8.8",
            "26.10.3.11",
            "84.168.27.12",
            "127.0.0.1",
            "186.27.16.2",
            "255.255.255.255",
            "10",
            "10.0.0",
            "10.0.0:0",
            "10/0.0.0",
            "10.0\n0.0",
            "10.0.0 0",
            "10.0.0.a",
            "999.0.0.0",
            "10.999.0.0",
            "10.0.756.0",
            "ip-10-0-0-256",
            "2050:10.0.0.0bla",
            "205010.0.0.0:bla",
            "abcd10.0.0.0bla",
            "abcd10.0.0.999",
            "ip-10-0-0-9999",
            "ship-192-168-0-5",
            "15.10.0.0.0.12.27",
            "100.10.0.0.0.10.12",
            "255.10.0.0.0:6555",
            "172.30.10.10.10.0.0.0",
            "172.30.10.10.10.0.0.0:6555",
            "ip-9-255-255-255",
            "ip-11-0-0-0",
            "ip-172-15-255-255",
            "ip-172-32-0-0",
            "ip-192-167-255-255",
            "ip-192-169-0-0",
            "ip-8-8-8-8",
            "ip-26-10-3-11",
            "ip-84-168-27-12",
            "ip-127-0-0-1",
            "ip-186-27-16-2",
            "ip-255-255-255-255",
            "ip-10",
            "ip-10-0-0",
            "ip-10-0-0:0",
            "ip-10/0-0-0",
            "ip-10-0\n0-0",
            "ip-10-0-0 0",
            "ip-10-0-0-a",
            "ip-999-0-0-0",
            "ip-10-999-0-0",
            "ip-10-0-756-0",
            "ip- 10-0-0-0 ",
            "ip-\n10-0-0-0\t",
            "10-0-0-0",
            "2050ip-10-0-0-0bla",
            "gossip-10-0-0-0bla",
            "ip-10-0-0-999",
            "ip-10-0-0-9999999",
            "IP-10-0-0-0:",
            "/IP-10-01-07-17.jpg",
            // Those of the other two ranges end where another number follows.
            "ip-192-168-0-5-1",
            "ip-172-16-0-5-1",
        ] {
            assert_eq!(address(body), None, "{body}");
        }
        assert!(hits(rule(2), "GET https://www.example.com/ HTTP/1.1", "HTTP/1.1 200 OK\nContent-Type: image/jpeg\n\nhttps://192.168.36.127/").is_empty());
    }

    #[test]
    fn all_private_addresses_of_a_page_are_one_hit() {
        for (body, evidence, all) in [
            ("10.0.0.0:128 ip-192-168-0-0", "10.0.0.0:128", "10.0.0.0:128\nip-192-168-0-0\n"),
            ("ip-10-0-0-0:128:192.168.0.0", "ip-10-0-0-0:128", "ip-10-0-0-0:128\n192.168.0.0\n"),
            ("172.16.0.0/ip-10-0-0-0:128:192.168.0.0", "172.16.0.0", "172.16.0.0\nip-10-0-0-0:128\n192.168.0.0\n"),
        ] {
            assert_eq!(addresses(Threshold::Medium, "https://www.example.com/", body), [(evidence.to_string(), all.to_string())]);
        }
    }

    #[test]
    fn the_address_that_was_asked_is_no_news() {
        for host in ["10.0.2.2", "ip-10-0-2-2"] {
            for port in [":45876", ":8081", ":98", ""] {
                let whole = format!("{host}{port}");
                assert_eq!(addresses(Threshold::Medium, &format!("http://{whole}/"), &whole), [], "{whole}");
            }
        }
        let low = addresses(Threshold::Low, "https://192.168.36.127:8123/", "192.168.36.127");
        assert_eq!(low, [("192.168.36.127".to_string(), "192.168.36.127\n".to_string())]);
    }

    #[test]
    fn a_banner_in_an_error_page_is_found() {
        for (threshold, status, banner, evidence) in [
            (Threshold::Medium, 307, "", None),
            (Threshold::Medium, 404, "Squid/2.5.STABLE4", Some("Squid/2.5")),
            (Threshold::Medium, 500, "Apache Tomcat/9.0.12", Some("Tomcat/9.0.12")),
            (Threshold::Medium, 404, "nginx/1.18.0", Some("nginx/1.18.0")),
            (Threshold::Medium, 999, "Apache/2.4.17", Some("Apache/2.4.17")),
            (Threshold::Medium, 200, "Apache/2.4.17", None),
            (Threshold::Medium, 307, "Apache/2.4.17", None),
            (Threshold::Low, 307, "Apache/2.4.17", None),
            (Threshold::Low, 200, "Jetty://9.4z-SNAPSHOT", Some("Jetty://9.4")),
        ] {
            let response = format!("HTTP/1.1 {status} X\n\n<html><body>{banner}</body></html>");
            let hits = hits_at(rule(10009), threshold, "GET http://example.com/ HTTP/1.1", &response);
            assert_eq!(hits.iter().map(|h| h.evidence.as_str()).collect::<Vec<_>>(), Vec::from_iter(evidence), "{status} {banner}");
        }
    }

    #[test]
    fn a_listing_of_a_directory_names_its_server() {
        let (apache, iis) = ("<title>Index of /htdocs</title>", "<pre><A HREF=\"/\">[To Parent Directory]</A><br><br>");
        let iis_page = format!(
            "<html><head><title>somesite.net - /site/</title> </head><body><H1>somesite.net - /site/</H1><hr>{iis} 6/12/2014  3:25 AM        &lt;dir&gt; \
                <A HREF=\"/site/file.ext/\">file.ext</A><br></pre><hr></body></html>"
        );
        for (body, found) in [
            ("", None),
            ("<html><H1>Some Title</H1></html>", None),
            (&format!("<html>{apache}</html>"), Some((apache, "Web server identified: Apache 2"))),
            (&iis_page, Some((iis, "Web server identified: Microsoft IIS"))),
        ] {
            let hits = hits(rule(10033), "GET http://example.com/ HTTP/1.1", &html(body));
            assert_eq!(hits.iter().map(|h| (h.evidence.as_str(), h.other.as_str())).collect::<Vec<_>>(), Vec::from_iter(found));
            assert!(hits.iter().all(|h| (h.name.as_ref(), h.risk, h.confidence) == ("Directory Browsing", Severity::Medium, Confidence::Firm)));
        }
    }

    #[test]
    fn a_redirect_with_a_large_body_or_with_links_is_found() {
        let location = "Location: http://example.com\n";
        let (allowed, large) = ("\0".repeat(318), "\0".repeat(319));
        let links = "<html><a href=\"http://example.com\">Home</a><br><a href=\"http://example.com/admin\">Admin</a></html>";
        let big = "Location header URI length: 18 [http://example.com].\nPredicted response size: 318.\nResponse Body Length: 319.";
        for (status, headers, body, found) in [
            (301, location, allowed.as_str(), None),
            (301, location, &large, Some(("10044-1", big))),
            (301, location, links, Some(("10044-2", "The response contained 2 occurrences of \"HREF\"."))),
            (304, location, &large, None),
            (404, location, &large, None),
            (301, "", &large, None),
        ] {
            let hits = hits(rule(10044), "GET http://example.com HTTP/1.1", &format!("HTTP/1.1 {status} X\n{headers}\n{body}"));
            assert_eq!(hits.iter().map(|h| (h.kind.id, h.other.as_str())).collect::<Vec<_>>(), Vec::from_iter(found), "{status}");
        }
    }

    #[test]
    fn a_large_body_that_was_sent_packed_makes_no_big_redirect() {
        let mut packed = b"HTTP/1.1 301 X\r\nLocation: /a\r\nContent-Encoding: gzip\r\n\r\n".to_vec();
        GzEncoder::new("a".repeat(9999).as_bytes(), Compression::best()).read_to_end(&mut packed).unwrap();
        let e = Exchange::new(HttpService::new("example.com", 443, true), HttpMessage::new(b"GET / HTTP/1.1\r\n\r\n".to_vec()), HttpMessage::new(packed));
        assert_eq!(e.body().len(), 9999);
        let mut hits = Vec::new();
        big_redirect(&e, Threshold::Medium, &mut hits);
        assert!(hits.is_empty());
    }

    #[test]
    fn a_path_in_a_page_that_is_no_success_is_found() {
        let not_found =
            "\n<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>Cannot GET /</pre>\n</body>\n</html>\n";
        let views = |path: &str| format!("<pre>Error: Failed to lookup view &quot;no&quot; in views directory &quot;{path}&quot;<br>");
        let windows = "D:\\Progra~1\\testingServer/public&quot;<br>";
        let mut cases = vec![
            (200, "/home/servers/".to_string(), None),
            (404, not_found.into(), None),
            (404, views("D:\\Progra~1\\testingServer/public"), Some(windows)),
            (404, views("/home/Software/testingServer/"), Some("/home/")),
            (404, "<html><body><a href='/student/dashboard/en-us.'>Dashboard</a></body></html>".into(), None),
        ];
        let paths = [
            "c:\\Program Files\\",
            "f:\\Users\\",
            "c:\\Windows\\",
            "c:\\ProgramData\\",
            "c:\\Progra~1\\",
            "/bin/",
            "/usr/",
            "/mnt/",
            "/proc/",
            "/sbin/",
            "/dev/",
            "/lib/",
            "/tmp/",
            "/opt/",
            "/home/",
            "/var/",
            "/root/",
            "/etc/",
            "/Applications/",
            "/Volumes/",
            "/System/",
            "/Developer/",
            "/Library/",
            "/Users/",
        ];
        cases.extend(paths.map(|path| (404, format!("Error : Cant find{path}"), Some(path))));
        for (status, body, evidence) in cases {
            let hits = hits(rule(110009), "GET http://example.com HTTP/1.1", &format!("HTTP/1.1 {status} X\n\n{body}"));
            assert_eq!(hits.iter().map(|h| h.evidence.as_str()).collect::<Vec<_>>(), Vec::from_iter(evidence), "{body}");
            assert!(hits.iter().all(|h| h.risk == Severity::Low));
        }
    }

    #[test]
    fn every_rule_takes_a_hostile_page_in_its_stride() {
        let request = "GET http://example.com/a;jsessionid=12345678?a=b HTTP/1.1\nReferer: http://example.org/?user";
        for part in [
            "10.10.10.",
            "ip-10-0-0-0-",
            "ip-192-168-0-5-",
            "<title>Index of /",
            "<b>Warning</b>: ",
            "c:\\Users\\",
            "'",
            "src = ",
            "href=https://example.com ",
            "Table '",
            "\u{e9}",
        ] {
            let body = part.repeat(1_000_000 / part.len());
            for status in [200, 404] {
                let e = crate::scanner::passive::testing::exchange(request, &format!("HTTP/1.1 {status} X\nContent-Type: text/html\n\n{body}"));
                let started = std::time::Instant::now();
                RULES.iter().chain(crate::scanner::passive::source_code::RULES).for_each(|r| (r.check)(&e, Threshold::Low, &mut Vec::new()));
                assert!(started.elapsed().as_secs() < 20, "{part}: {:?}", started.elapsed());
            }
        }
    }
}
