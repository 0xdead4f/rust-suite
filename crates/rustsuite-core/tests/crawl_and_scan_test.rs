//! A real crawl of a site on this computer, its pages read by the passive scan, down to the list of findings.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use rustsuite_core::agent::scan::Severity;
use rustsuite_core::core::{HttpClient, HttpClientOptions, HttpMessage, HttpService, LogEntry, Settings, SuiteContext};
use rustsuite_core::crawler::{self, CrawlOptions, CrawlState, Crawls};
use rustsuite_core::issues::Issue;
use rustsuite_core::scanner::active::{ActiveScanOptions, ActiveScans};
use rustsuite_core::scanner::passive::PassiveScanner;

/// The settings are the process's: one case at a time.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    let turn = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    Settings::in_memory();
    turn
}

/// A site whose pages `page` writes, given the method and the target. It notes what was asked of it.
struct Site {
    service: HttpService,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Site {
    fn serve(page: fn(&str) -> String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let service = HttpService::new("127.0.0.1", listener.local_addr().unwrap().port().into(), false);
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let heard = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let heard = heard.clone();
                std::thread::spawn(move || answer(stream, page, &heard));
            }
        });
        Site { service, asked }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

fn answer(stream: TcpStream, page: fn(&str) -> String, asked: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let (mut first, mut length) = (String::new(), 0);
    reader.read_line(&mut first).unwrap();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((_, value)) = line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
            length = value.trim().parse().unwrap();
        }
    }
    std::io::copy(&mut reader.take(length), &mut std::io::sink()).unwrap();
    let line = first.rsplit_once(' ').map_or("", |(line, _)| line).to_string();
    let _ = (&stream).write_all(page(&line).as_bytes());
    asked.lock().unwrap().push(line);
}

fn response(status: &str, headers: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// A shop with much that is wrong.
fn shop(line: &str) -> String {
    let html = "Content-Type: text/html; charset=utf-8\r\nServer: Apache/2.4.1 (Unix)\r\nX-Powered-By: PHP/5.4.1\r\n";
    match line {
        "GET /" => response(
            "200 OK",
            &format!("{html}Set-Cookie: session=abc123; Path=/\r\n"),
            "<html><head><title>Shop</title><script src=\"http://cdn.elsewhere.example/a.js\"></script><script src=\"/js/jquery.js\"></script></head>\
             <body><a href=\"/login\">Sign in</a><a href=\"/item?id=1\">A lamp</a><a href='files/'>Files</a><a href=\"/logout\">Sign out</a>\
             <a href=\"http://elsewhere.example/\">Our friends</a></body></html>",
        ),
        "GET /robots.txt" => response("200 OK", "Content-Type: text/plain\r\n", "User-agent: *\nDisallow: /hidden/\n"),
        "GET /sitemap.xml" => response("200 OK", "Content-Type: application/xml\r\n", "<?xml version=\"1.0\"?><urlset></urlset>"),
        "GET /item?id=1" => response(
            "500 Internal Server Error",
            html,
            "<html><body>You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version</body></html>",
        ),
        "GET /files/" => response("200 OK", html, "<html><head><title>Index of /files</title></head><body><h1>Index of /files</h1><a href=\"old.html\">old.html</a></body></html>"),
        "GET /files/old.html" => response("200 OK", html, "<html><body><form action=\"/search\" method=\"post\"><input name=\"q\"></form><!-- TODO: remove this --></body></html>"),
        "GET /hidden/" => response("200 OK", html, "<html><body>The database is at 192.168.4.17</body></html>"),
        "GET /js/jquery.js" => response("200 OK", "Content-Type: application/javascript\r\n", "/*! jQuery v1.8.0 jquery.com | jquery.org/license */\n(function(a,b){})(window);"),
        "POST /search" => response("200 OK", html, "<html><body>Nothing found</body></html>"),
        _ => response("404 Not Found", html, "<html><body>There is no such page</body></html>"),
    }
}

/// One that does as it should.
fn sound(line: &str) -> String {
    let html = "Content-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; \
        frame-ancestors 'none'; base-uri 'none'\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n";
    match line {
        "GET /" => response(
            "200 OK",
            &format!("{html}Set-Cookie: session=abc123; Path=/; HttpOnly; SameSite=Strict\r\n"),
            "<html><head><title>Notes</title></head><body><a href=\"/about\">About</a></body></html>",
        ),
        "GET /about" => response("200 OK", html, "<html><head><title>About</title></head><body>Notes for all</body></html>"),
        _ => response("404 Not Found", html, "<html><head><title>None</title></head><body>There is no such page</body></html>"),
    }
}

fn get(service: &HttpService, path: &str) -> HttpMessage {
    HttpMessage::new(format!("GET {path} HTTP/1.1\r\nHost: {}:{}\r\n\r\n", service.host(), service.port()).into_bytes())
}

/// What the scan made of a crawl of `site` from its first page on.
fn findings(ctx: &Arc<SuiteContext>, site: &Site) -> Vec<Issue> {
    let (scanner, crawls) = (PassiveScanner::new(ctx), Crawls::new(ctx));
    let crawl = crawls.start(site.service.clone(), &get(&site.service, "/"), CrawlOptions::default()).unwrap();
    crawl.wait();
    assert_eq!(crawl.state(), CrawlState::Finished);
    let started = Instant::now();
    while scanner.left() > 0 {
        assert!(started.elapsed() < Duration::from_secs(20), "the scan does not end");
        std::thread::sleep(Duration::from_millis(5));
    }
    ctx.issues().all()
}

#[test]
fn a_crawl_brings_the_weaknesses_of_a_site_to_the_list_of_findings() {
    let _turn = serial();
    let (ctx, site) = (SuiteContext::new(), Site::serve(shop));
    let issues = findings(&ctx, &site);

    let asked = site.asked();
    let once: BTreeSet<_> = asked.iter().cloned().collect();
    assert_eq!(once.len(), asked.len(), "each is asked for once: {asked:?}");
    let all = ["GET /", "GET /robots.txt", "GET /sitemap.xml", "GET /item?id=1", "GET /files/", "GET /files/old.html", "GET /hidden/", "GET /js/jquery.js", "POST /search"];
    assert!(all.iter().all(|line| once.contains(*line)), "{asked:?}");
    assert!(!once.contains("GET /logout") && !once.contains("GET /login"), "it stays signed in");

    let entries = ctx.store().all();
    assert_eq!(entries.len(), asked.len());
    assert!(entries.iter().all(|e| e.tool() == crawler::TOOL && e.service() == &site.service));

    let rules: BTreeSet<_> = issues.iter().filter_map(|i| i.rule.as_deref()).map(|id| id.split('-').next().unwrap()).collect();
    let expected = [
        ("10003", "a library with known holes"),
        ("10010", "a cookie that scripts can read"),
        ("10017", "a script of another site"),
        ("10020", "no protection from framing"),
        ("10021", "no X-Content-Type-Options"),
        ("10036", "the version in Server"),
        ("10037", "X-Powered-By"),
        ("10038", "no Content-Security-Policy"),
        ("10054", "a cookie without SameSite"),
        ("10202", "a form without a token"),
        ("10033", "a list of files"),
        ("90022", "an error message"),
        ("2", "a private address"),
        ("10027", "a comment"),
    ];
    let missed: Vec<_> = expected.iter().filter(|(id, _)| !rules.contains(id)).collect();
    assert!(missed.is_empty(), "not found: {missed:?} in {rules:?}");
    // Each leads to a request that shows it, on this site.
    for issue in &issues {
        let f = &issue.finding;
        assert_eq!(HttpService::parse(&f.url).as_ref(), Some(&site.service), "{}", f.title);
        assert!(!f.detail.is_empty() && f.requests.iter().all(|n| entries.iter().any(|e| e.number() == *n)), "{}", f.title);
    }
    let private = issues.iter().find(|i| i.rule.as_deref() == Some("2")).unwrap();
    assert!(private.finding.detail.contains("192.168.4.17") && private.finding.url.ends_with("/hidden/"), "{private:?}");
}

#[test]
fn a_sound_site_has_nothing_worse_than_remarks() {
    let _turn = serial();
    let (ctx, site) = (SuiteContext::new(), Site::serve(sound));
    let worse: Vec<_> = findings(&ctx, &site).into_iter().filter(|i| i.finding.severity != Severity::Info).map(|i| (i.finding.title, i.finding.detail)).collect();
    assert!(worse.is_empty(), "{worse:#?}");
    assert!(site.asked().contains(&"GET /about".to_string()));
}

#[test]
fn a_crawl_keeps_to_the_scope() {
    let _turn = serial();
    let (ctx, site) = (SuiteContext::new(), Site::serve(shop));
    ctx.scope().include_url(&site.service, Some("/files/"), false);
    let crawls = Crawls::new(&ctx);
    assert!(crawls.start(site.service.clone(), &get(&site.service, "/"), CrawlOptions::default()).is_err(), "it would start outside");
    crawls.start(site.service.clone(), &get(&site.service, "/files/"), CrawlOptions::default()).unwrap().wait();
    let asked = site.asked();
    assert!(asked.contains(&"GET /files/old.html".to_string()) && asked.iter().all(|line| line.starts_with("GET /files/")), "{asked:?}");
}

/// A URL-decoded form value, `+` for space.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(byte) = u8::from_str_radix(&s[i + 1..i + 3], 16)
        {
            out.push(byte as char);
            i += 3;
        } else {
            out.push(if b[i] == b'+' { ' ' } else { b[i] as char });
            i += 1;
        }
    }
    out
}

/// The decoded value of query parameter `name` in a request line such as `GET /p?q=hi&id=1`.
fn value_of(line: &str, name: &str) -> String {
    line.split(['?', '&'])
        .skip(1)
        .find_map(|pair| pair.split_once('=').filter(|(n, _)| *n == name))
        .map(|(_, v)| percent_decode(v.split(' ').next().unwrap_or(v)))
        .unwrap_or_default()
}

/// A site that is wrong in several ways at once, each reached through a different query parameter, so one active scan raises
/// several kinds of finding. The whole request line is decoded for the checks, since only one parameter is attacked at a time.
fn vulnerable(line: &str) -> String {
    let html = "Content-Type: text/html; charset=utf-8\r\n";
    let decoded = percent_decode(line);
    if decoded.contains('\'') {
        // A stray quote reaches the database.
        return response(
            "500 Internal Server Error",
            html,
            "<html><body>You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version</body></html>",
        );
    }
    if decoded.contains("etc/passwd") {
        // A value naming a file, or a command reading one, is obeyed.
        return response("200 OK", "Content-Type: text/plain\r\n", "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1::/usr/sbin:/usr/sbin/nologin");
    }
    if decoded.contains("rsredir.invalid") {
        // A value decides the redirect destination.
        return "HTTP/1.1 302 Found\r\nLocation: https://rsredir.invalid/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string();
    }
    // Otherwise the `q` value is echoed into the page unescaped.
    let q = value_of(line, "q");
    response("200 OK", html, &format!("<html><body>Results for {q}</body></html>"))
}

#[test]
fn an_active_scan_brings_the_weaknesses_of_a_target_to_the_list_of_findings() {
    let _turn = serial();
    let (ctx, site) = (Arc::new(SuiteContext::new()), Site::serve(vulnerable));
    // A request that touches every hole, each through its own parameter.
    let request = get(&site.service, "/page?q=hi&id=1&file=home&go=/here");
    // The target carries the site's real answer to the untouched request, as the history would hold it.
    let answer = HttpClient::new().send(&site.service, &request, &HttpClientOptions::new());
    let target = Arc::new(LogEntry::new("proxy", site.service.clone(), request));
    target.set_response(answer.response.expect("the site answers"));
    ctx.store().add(&target);

    let scans = ActiveScans::new(&ctx);
    let scan = scans.start(vec![target], ActiveScanOptions::default()).expect("the scan starts");
    let started = Instant::now();
    scan.wait();
    assert!(started.elapsed() < Duration::from_secs(30), "the scan does not end");

    let issues = ctx.issues().all();
    let rules: BTreeSet<_> = issues.iter().filter_map(|i| i.rule.as_deref()).collect();
    let expected = [("40012", "reflected XSS"), ("40018", "SQL injection"), ("6", "path traversal"), ("90020", "OS command injection"), ("20019", "an open redirect")];
    let missed: Vec<_> = expected.iter().filter(|(id, _)| !rules.contains(id)).collect();
    assert!(missed.is_empty(), "not found: {missed:?} in {rules:?}");

    // The attacks were recorded, and every finding points at a recorded request on this site.
    let entries = ctx.store().all();
    assert!(entries.iter().any(|e| e.tool() == "scanner"), "the attacks are recorded");
    for issue in &issues {
        let f = &issue.finding;
        assert_eq!(HttpService::parse(&f.url).as_ref(), Some(&site.service), "{}", f.title);
        assert!(!f.detail.is_empty() && f.requests.iter().all(|n| entries.iter().any(|e| e.number() == *n)), "{}", f.title);
    }
}

#[test]
fn an_active_scan_of_a_sound_target_finds_nothing() {
    let _turn = serial();
    let (ctx, site) = (Arc::new(SuiteContext::new()), Site::serve(sound));
    let request = get(&site.service, "/?q=hi&id=1");
    let answer = HttpClient::new().send(&site.service, &request, &HttpClientOptions::new());
    let target = Arc::new(LogEntry::new("proxy", site.service.clone(), request));
    target.set_response(answer.response.expect("the site answers"));
    ctx.store().add(&target);
    let scans = ActiveScans::new(&ctx);
    scans.start(vec![target], ActiveScanOptions::default()).expect("the scan starts").wait();
    assert!(ctx.issues().all().is_empty(), "{:?}", ctx.issues().all());
}
