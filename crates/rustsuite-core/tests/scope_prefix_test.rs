use rustsuite_core::core::{Bytes, HttpMessage, HttpMode, HttpService, Scope, ScopeRule};

fn https() -> HttpService {
    HttpService::new("example.com", 443, true)
}
fn http() -> HttpService {
    HttpService::new("example.com", 80, false)
}
fn sub() -> HttpService {
    HttpService::new("api.example.com", 443, true)
}
fn other() -> HttpService {
    HttpService::new("example.net", 443, true)
}

#[test]
fn a_prefix_covers_the_path_under_it_on_that_scheme_and_host() {
    let s = Scope::new();
    s.include_mut().push(ScopeRule::prefix("https://example.com/app", false).unwrap());
    assert!(s.is_in_scope(&https(), "/app"), "the prefix itself");
    assert!(s.is_in_scope(&https(), "/app/login"), "below it");
    assert!(s.is_in_scope(&https(), "/application"), "a plain string prefix");
    assert!(!s.is_in_scope(&https(), "/admin"), "another path");
    assert!(!s.is_in_scope(&http(), "/app"), "another scheme");
    assert!(!s.is_in_scope(&sub(), "/app"), "a subdomain without the option");
    assert!(!s.is_in_scope(&other(), "/app"), "another host");
}

#[test]
fn include_subdomains_widens_the_host_match() {
    let s = Scope::new();
    s.include_mut().push(ScopeRule::prefix("https://example.com", true).unwrap());
    assert!(s.is_in_scope(&sub(), "/"), "api.example.com");
    assert!(s.is_in_scope(&https(), "/"), "the host itself");
    assert!(!s.is_in_scope(&HttpService::new("notexample.com", 443, true), "/"), "not a suffix trick");
}

#[test]
fn a_bare_host_matches_any_scheme_and_port() {
    let s = Scope::new();
    let mut bare = ScopeRule::default();
    bare.prefix = Some("example.com".to_string());
    s.include_mut().push(bare);
    assert!(s.is_in_scope(&https(), "/"), "https");
    assert!(s.is_in_scope(&http(), "/x"), "http");
    assert!(s.is_in_scope(&HttpService::new("example.com", 8443, true), "/"), "another port");
    assert!(!s.is_in_scope(&sub(), "/"), "not subdomains");
}

#[test]
fn prefixes_are_normalised_and_never_added_twice() {
    assert_eq!(Scope::normalise_prefix(" Example.COM/App ").as_deref(), Some("https://example.com/App"), "scheme added, host lowered, path kept");
    assert_eq!(Scope::normalise_prefix("http://example.com:80/").as_deref(), Some("http://example.com"), "default port and bare slash dropped");
    assert_eq!(Scope::normalise_prefix("https://example.com:8443/a").as_deref(), Some("https://example.com:8443/a"), "other port kept");
    assert_eq!(Scope::normalise_prefix("http://my_host/a|b?q").as_deref(), Some("http://my_host/a|b"), "a host and a path no standard allows");
    assert!(Scope::normalise_prefix("not a url").is_none(), "plain words are not a prefix");
    let s = Scope::new();
    s.include_url(&https(), Some("/app"), false);
    s.include_url(&https(), Some("/app"), false);
    assert_eq!(s.include().len(), 1, "one rule");
    assert_eq!(s.include()[0].prefix.as_deref(), Some("https://example.com/app"), "as a prefix");
}

#[test]
fn remove_from_scope_drops_an_exact_rule_else_excludes() {
    let s = Scope::new();
    s.include_url(&https(), Some("/"), true);
    s.include_url(&https(), Some("/app"), false);
    s.remove_url(&https(), Some("/app"), false);
    assert_eq!(s.include().len(), 1, "the exact rule went");
    assert!(s.is_in_scope(&https(), "/app"), "still in scope through the host rule");
    s.remove_url(&https(), Some("/app"), false);
    assert!(!s.is_in_scope(&https(), "/app"), "now excluded");
    assert!(s.is_in_scope(&https(), "/other"), "the rest of the host stays");
}

#[test]
fn rules_describe_themselves() {
    assert_eq!(ScopeRule::prefix("https://example.com", true).unwrap().describe(), "https://example.com", "a prefix");
    assert_eq!(ScopeRule::new("any", "", "", "logout").describe(), "file matches logout", "an advanced rule");
}

#[test]
fn a_request_is_in_scope_only_if_what_its_path_leads_to_is() {
    let s = Scope::new();
    s.include_url(&https(), Some("/app"), false);
    s.exclude_url(&https(), Some("/app/logout"), false);
    let ordinary = [
        "/app",
        "/app/a%20b",
        "/app/x/../y",
        "/app/a+b",
        "/app/%zz",
        "/app/%3F",
        "/app/a%2Fb",
        "/app/caf%C3%A9",
        "/app/caf%E9",
        "/app/i;v=1/x",
        "/app/to/https://h//x",
        "/app/%2525",
        "/app/%C0%B4%C1%A6.html",
    ];
    for path in ordinary {
        assert!(s.is_request_in_scope(&https(), path), "{path}");
    }
    for path in [
        "/admin",
        "/app/../admin",
        "/app/%2e%2E/admin",
        "/app/..%2fadmin",
        "/app/%252e%252e/admin",
        "/app/%3F/../../admin",
        "/app/x\\..\\..\\admin",
        "/app/%6cogout",
        "/app/./logout",
        "/app//logout",
        "/app\\logout",
        "/app/a\\b/../logout",
        "/app/a//../logout",
        "/app/x/..;/logout",
        "/app/;a/logout",
        "/app/a;%2fb/%2e%2e/logout",
        "/app/%256cogout",
        "/app/%u006cogout",
        "/app/log%0aout",
        "/app/Logout",
        "/app/..#",
        "/app/x/..%c0%aflogout",
        "/app/%e0%81%acogout",
        &format!("/app/%{}", "25".repeat(200)),
        "",
        "@example.net/app",
        "HTTP://example.com/app",
    ] {
        assert!(!s.is_request_in_scope(&https(), path), "{path}");
    }
}

#[test]
fn a_whole_host_takes_any_path_but_the_start_of_another_host() {
    let s = Scope::new();
    s.include_url(&https(), None, true);
    s.exclude_url(&other(), Some("/logout"), false);
    for path in ["", "*", "/", "//x", "/..;/%c0%af", "/%2525252525252525"] {
        assert!(s.is_request_in_scope(&https(), path), "{path}");
    }
    for path in ["@example.net/", ".example.net/", ":8080/", "HTTP://example.com/"] {
        assert!(!s.is_request_in_scope(&https(), path), "{path}");
    }
    s.exclude_url(&https(), Some("/logout"), false);
    for path in ["", "*", "/", "/a//b", "/a;x/%20", "/log"] {
        assert!(s.is_request_in_scope(&https(), path), "{path}");
    }
}

#[test]
fn a_rule_is_read_as_the_path_is() {
    let s = Scope::new();
    s.include_url(&https(), Some("/a%20b//c"), false);
    s.include_mut().push(ScopeRule::new("https", "", "", r"^/page;v=\d+$"));
    s.include_mut().push(ScopeRule::new("https", "", "", r"^/%7euser/"));
    for path in ["/a%20b//c/d", "/a%20b//c/x/../d", "/page;v=1", "/%7Euser/x"] {
        assert!(s.is_request_in_scope(&https(), path), "{path}");
    }
    assert!(!s.is_request_in_scope(&https(), "/%7euser/../x"));
    s.include_url(&https(), None, true);
    s.exclude_mut().push(ScopeRule::prefix("https://example.com/caf\u{e9}", false).unwrap());
    s.exclude_url(&https(), Some("/%6Cogout"), false);
    s.exclude_mut().push(ScopeRule::new("any", "", "", "^/del%20all$"));
    for path in ["/caf%C3%A9", "/caf\u{c3}\u{a9}/x", "/logout", "/%64el%20all", "/del%20all%3Fx"] {
        assert!(!s.is_request_in_scope(&https(), path), "{path}");
    }
}

#[test]
fn a_request_is_in_scope_only_if_no_other_can_be_read_in_it() {
    let s = Scope::new();
    s.include_url(&https(), None, true);
    let sent = |text: &str, mode| s.is_message_in_scope(&https(), &HttpMessage::new(Bytes::bytes(text)), mode);
    let hidden = "POST /ok HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /logout HTTP/1.1\r\n\r\n";
    assert!(sent(hidden, HttpMode::Http1), "nothing of the host is out of scope");
    s.exclude_mut().push(ScopeRule::new("any", r"^cdn\.example\.net$", "", ""));
    assert!(sent(hidden, HttpMode::Http1), "a rule about another host");
    for (text, allowed) in [
        ("GET http://cdn.example.net/x HTTP/1.1\r\nHost: example.com\r\n\r\n", false),
        ("GET /x HTTP/1.1\r\nHost: example.com\r\nhost: CDN.example.net\r\n\r\n", false),
        ("GET http://elsewhere.example/x HTTP/1.1\r\nHost: a.example\r\n\r\n", true),
    ] {
        assert_eq!(sent(text, HttpMode::Http1), allowed, "the server may stand for the excluded site too: {text}");
    }
    // The server may go by the name alone, whatever the rest says.
    s.exclude_mut().clear();
    s.exclude_mut().push(ScopeRule::prefix("https://cdn.example.net", false).unwrap());
    assert!(sent(hidden, HttpMode::Http1));
    for text in [
        "GET http://cdn.example.net/x HTTP/1.1\r\nHost: example.com\r\n\r\n",
        "CONNECT cdn.example.net:443 HTTP/1.1\r\n\r\n",
        "GET /x HTTP/1.1\r\nHost: cdn.example.net:1\r\n\r\n",
        "GET /x HTTP/1.1\r\nHost: cdn.example.net:x\r\n\r\n",
        "GET /x HTTP/1.1\r\nHost: cdn.example.net:80@example.com\r\n\r\n",
        "GET /x HTTP/1.1\r\nHost: cdn.example.net.\r\n\r\n",
        "GET /x HTTP/1.1\r\nHost:\r\n cdn.example.net\r\n\r\n",
        "POST /ok HTTP/1.1\r\nHost: example.com\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\nGET /x HTTP/1.1\r\nHost: cdn.example.net\r\n\r\n",
    ] {
        assert!(!sent(text, HttpMode::Http1), "{text}");
    }
    let mention = "POST /go?to=https://cdn.example.net/ HTTP/1.1\r\nHost: example.com:443\r\nReferer: https://cdn.example.net/\r\nContent-Length: 15\r\n\r\ncdn.example.net";
    assert!(sent(mention, HttpMode::Http1), "it goes to no other site for naming one");
    s.exclude_url(&https(), Some("/logout"), false);
    let ordinary = [
        "GET /ok HTTP/1.1\r\nHost: h\r\n\r\n",
        "GET ?x=1 HTTP/1.1\r\n\r\n",
        "OPTIONS * HTTP/1.1\r\n\r\n",
        "GET https://example.com/ok?x HTTP/1.1\r\n\r\n",
        "POST /caf\u{c3}\u{a0} HTTP/1.1\r\nContent-Length: 1\r\n\r\na",
        "POST /ok HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n0\r\n\r\n",
    ];
    for text in ordinary {
        assert!(sent(text, HttpMode::Http1), "{text}");
    }
    let refused = [
        hidden,
        "GET /ok HTTP/1.1\r\nHost: h\r\n\r\nGET /logout HTTP/1.1\r\n\r\n",
        "GET  /logout HTTP/1.1\r\n\r\n",
        "GET  /logout\r\n\r\n",
        "GET\t/logout /ok HTTP/1.1\r\n\r\n",
        "GET /ok /../logout HTTP/1.1\r\n\r\n",
        "GET https://example.com\\logout HTTP/1.1\r\n\r\n",
    ];
    for text in refused {
        assert!(!sent(text, HttpMode::Http1), "{text}");
    }
    assert!(sent(hidden, HttpMode::Http2), "there the library frames it");
}
