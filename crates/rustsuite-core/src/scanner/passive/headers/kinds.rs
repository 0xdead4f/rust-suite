//! What the rules on headers raise, in ZAP's words.

use crate::scanner::{Confidence, Kind, Severity};

pub static CONTENT_TYPE_MISSING: Kind = Kind {
    id: "10019-1",
    name: "Content-Type Header Missing",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "The Content-Type header was either missing or empty.",
    solution: "Ensure each page is setting the specific and appropriate content-type value for the content being delivered.",
    references: &["https://learn.microsoft.com/en-us/previous-versions/windows/internet-explorer/ie-developer/compatibility/gg622941(v=vs.85)"],
    cwe: 345,
    wasc: 12,
};

pub static CONTENT_TYPE_EMPTY: Kind = Kind { id: "10019-2", name: "Content-Type Header Empty", ..CONTENT_TYPE_MISSING };

const fn clickjacking(id: &'static str, name: &'static str, description: &'static str, solution: &'static str, references: &'static [&'static str]) -> Kind {
    Kind { id, name, risk: Severity::Medium, confidence: Confidence::Firm, description, solution, references, cwe: 1021, wasc: 15 }
}

pub static XFO_MISSING: Kind = clickjacking(
    "10020-1",
    "Missing Anti-clickjacking Header",
    "The response does not protect against 'ClickJacking' attacks. It should include either Content-Security-Policy with 'frame-ancestors' directive or X-Frame-Options.",
    "Modern Web browsers support the Content-Security-Policy and X-Frame-Options HTTP headers. Ensure one of them is set on all web pages returned by your site/app.\nIf you \
        expect the page to be framed only by pages on your server (e.g. it's part of a FRAMESET) then you'll want to use SAMEORIGIN, otherwise if you never expect the page \
        to be framed, you should use DENY. Alternatively consider implementing Content Security Policy's \"frame-ancestors\" directive.",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/X-Frame-Options"],
);

pub static XFO_MULTIPLE: Kind = clickjacking(
    "10020-2",
    "Multiple X-Frame-Options Header Entries",
    "X-Frame-Options (XFO) headers were found, a response with multiple XFO header entries may not be predictably treated by all user-agents.",
    "Ensure only a single X-Frame-Options header is present in the response.",
    &["https://datatracker.ietf.org/doc/html/rfc7034"],
);

pub static XFO_META: Kind = clickjacking(
    "10020-3",
    "X-Frame-Options Defined via META (Non-compliant with Spec)",
    "An X-Frame-Options (XFO) META tag was found, defining XFO via a META tag is explicitly not supported by the spec (RFC 7034).",
    "Ensure X-Frame-Options is set via a response header field. Alternatively consider implementing Content Security Policy's \"frame-ancestors\" directive.",
    &["https://datatracker.ietf.org/doc/html/rfc7034#section-4"],
);

pub static XFO_MALFORMED: Kind = clickjacking(
    "10020-4",
    "X-Frame-Options Setting Malformed",
    "An X-Frame-Options header was present in the response but the value was not correctly set.",
    "Ensure a valid setting is used on all web pages returned by your site (if you expect the page to be framed only by pages on your server (e.g. it's part of a FRAMESET) \
        then you'll want to use SAMEORIGIN, otherwise if you never expect the page to be framed, you should use DENY. Alternatively consider implementing Content Security \
        Policy's \"frame-ancestors\" directive.",
    &["https://datatracker.ietf.org/doc/html/rfc7034#section-2.1"],
);

pub const XFO_IN_CSP: &str = "The Content-Security-Policy does include a 'frame-ancestors' element which takes precedence over the X-Frame-Options header, which is why this \
    has been raised with a LOW risk.";

pub static CONTENT_TYPE_OPTIONS: Kind = Kind {
    id: "10021",
    name: "X-Content-Type-Options Header Missing",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The Anti-MIME-Sniffing header X-Content-Type-Options was not set to 'nosniff'. This allows older versions of Internet Explorer and Chrome to perform \
        MIME-sniffing on the response body, potentially causing the response body to be interpreted and displayed as a content type other than the declared content type. \
        Current (early 2014) and legacy versions of Firefox will use the declared content type (if one is set), rather than performing MIME-sniffing.",
    solution: "Ensure that the application/web server sets the Content-Type header appropriately, and that it sets the X-Content-Type-Options header to 'nosniff' for all web \
        pages.\nIf possible, ensure that the end user uses a standards-compliant and modern web browser that does not perform MIME-sniffing at all, or that can be directed \
        by the web application/web server to not perform MIME-sniffing.",
    references: &[
        "https://learn.microsoft.com/en-us/previous-versions/windows/internet-explorer/ie-developer/compatibility/gg622941(v=vs.85)",
        "https://community.owasp.org/Security_Headers",
    ],
    cwe: 693,
    wasc: 15,
};

pub const CONTENT_TYPE_OPTIONS_OTHER: &str = "This issue still applies to error type pages (401, 403, 500, etc.) as those pages are often still affected by injection issues, \
    in which case there is still concern for browsers sniffing pages away from their actual content type.\nWith the threshold High \
    this rule leaves out client and server errors.";

pub static HEARTBLEED: Kind = Kind {
    id: "10034",
    name: "Heartbleed OpenSSL Vulnerability (Indicative)",
    risk: Severity::High,
    confidence: Confidence::Tentative,
    description: "The TLS and DTLS implementations in OpenSSL 1.0.1 before 1.0.1g do not properly handle Heartbeat Extension packets, which allows remote attackers to obtain \
        sensitive information from process memory via crafted packets that trigger a buffer over-read, potentially disclosing sensitive information.",
    solution: "Update to OpenSSL 1.0.1g or later. Re-issue HTTPS certificates. Change asymmetric private keys and shared secret keys, since these may have been compromised, \
        with no evidence of compromise in the server log files.",
    references: &["https://nvd.nist.gov/vuln/detail/cve-2014-0160"],
    cwe: 119,
    wasc: 20,
};

const fn hsts(id: &'static str, name: &'static str, description: &'static str, solution: &'static str, references: &'static [&'static str]) -> Kind {
    Kind { id, name, risk: Severity::Low, confidence: Confidence::Certain, description, solution, references, cwe: 319, wasc: 15 }
}

pub static HSTS_MISSING: Kind = hsts(
    "10035-1",
    "Strict-Transport-Security Header Not Set",
    "HTTP Strict Transport Security (HSTS) is a web security policy mechanism whereby a web server declares that complying user agents (such as a web browser) are to interact \
        with it using only secure HTTPS connections (i.e. HTTP layered over TLS/SSL). HSTS is an IETF standards track protocol and is specified in RFC 6797.",
    "Ensure that your web server, application server, load balancer, etc. is configured to enforce Strict-Transport-Security.",
    &[
        "https://cheatsheetseries.owasp.org/cheatsheets/HTTP_Strict_Transport_Security_Cheat_Sheet.html",
        "https://community.owasp.org/Security_Headers",
        "https://en.wikipedia.org/wiki/HTTP_Strict_Transport_Security",
        "https://caniuse.com/stricttransportsecurity",
        "https://datatracker.ietf.org/doc/html/rfc6797",
    ],
);

pub static HSTS_DISABLED: Kind = hsts(
    "10035-2",
    "Strict-Transport-Security Disabled",
    "A HTTP Strict Transport Security (HSTS) header was found, but it contains the directive max-age=0 which disables the control and instructs browsers to reset any previous \
        HSTS related settings. See RFC 6797 for further details.\nHTTP Strict Transport Security (HSTS) is a web security policy mechanism whereby a web server declares that \
        complying user agents (such as a web browser) are to interact with it using only secure HTTPS connections (i.e. HTTP layered over TLS/SSL).",
    "Review the configuration of this control. Ensure that your web server, application server, load balancer, etc. is configured to set Strict-Transport-Security with an \
        appropriate max-age value.",
    &["https://datatracker.ietf.org/doc/html/rfc6797#section-6.2"],
);

pub static HSTS_MULTIPLE: Kind = hsts(
    "10035-3",
    "Strict-Transport-Security Multiple Header Entries (Non-compliant with Spec)",
    "HTTP Strict Transport Security (HSTS) headers were found, a response with multiple HSTS header entries is not compliant with the specification (RFC 6797) and only the \
        first HSTS header will be processed others will be ignored by user agents or the HSTS policy may be incorrectly applied.\nHTTP Strict Transport Security (HSTS) is a \
        web security policy mechanism whereby a web server declares that complying user agents (such as a web browser) are to interact with it using only secure HTTPS \
        connections (i.e. HTTP layered over TLS/SSL).",
    "Ensure that only one component in your stack: code, web server, application server, load balancer, etc. is configured to set or add a HTTP Strict-Transport-Security \
        (HSTS) header.",
    &["https://datatracker.ietf.org/doc/html/rfc6797#section-8.1"],
);

pub static HSTS_ON_PLAIN: Kind = Kind {
    risk: Severity::Info,
    ..hsts(
        "10035-4",
        "Strict-Transport-Security Header on Plain HTTP Response",
        "A HTTP Strict Transport Security (HSTS) header was found, but HSTS headers are ignored on plain (non-HTTPS) responses.\nHTTP Strict Transport Security (HSTS) is a \
            web security policy mechanism whereby a web server declares that complying user agents (such as a web browser) are to interact with it using only secure HTTPS \
            connections (i.e. HTTP layered over TLS/SSL).",
        "Review the configuration of this control. Ensure that your web server, application server, load balancer, etc. is configured to set Strict-Transport-Security for \
            HTTPS responses.",
        &["https://datatracker.ietf.org/doc/html/rfc6797#section-8.1"],
    )
};

pub static HSTS_NO_MAX_AGE: Kind = hsts(
    "10035-5",
    "Strict-Transport-Security Missing Max-Age (Non-compliant with Spec)",
    "A HTTP Strict Transport Security (HSTS) header was found, but it is missing the max-age directive (or the directive is missing a value). See RFC 6797 for further \
        details.\nHTTP Strict Transport Security (HSTS) is a web security policy mechanism whereby a web server declares that complying user agents (such as a web browser) \
        are to interact with it using only secure HTTPS connections (i.e. HTTP layered over TLS/SSL).",
    "Review the configuration of this control. Ensure that your web server, application server, load balancer, etc. is configured to set Strict-Transport-Security with an \
        appropriate max-age value.",
    &["https://datatracker.ietf.org/doc/html/rfc6797#section-6.2"],
);

pub static HSTS_META: Kind = hsts(
    "10035-6",
    "Strict-Transport-Security Defined via META (Non-compliant with Spec)",
    "A HTTP Strict Transport Security (HSTS) META tag was found, defining HTTP Strict Transport Security (HSTS) via a META tag is explicitly not supported by the spec (RFC \
        6797).",
    "Do not attempt to set HTTP Strict Transport Security (HSTS) via a META tag.",
    &["https://datatracker.ietf.org/doc/html/rfc6797#section-8.5"],
);

pub static HSTS_MALFORMED_MAX_AGE: Kind = hsts(
    "10035-7",
    "Strict-Transport-Security Max-Age Malformed (Non-compliant with Spec)",
    "A HTTP Strict Transport Security (HSTS) header was found, but it contains quotes preceding the max-age directive (the max-age value can be quoted, but the directive \
        itself cannot be). See RFC 6797 for further details.\nHTTP Strict Transport Security (HSTS) is a web security policy mechanism whereby a web server declares that \
        complying user agents (such as a web browser) are to interact with it using only secure HTTPS connections (i.e. HTTP layered over TLS/SSL).",
    "Review the configuration of this control. Ensure that your web server, application server, load balancer, etc. is configured to set Strict-Transport-Security with an \
        appropriate format.",
    &["https://datatracker.ietf.org/doc/html/rfc6797#section-6.1"],
);

pub static HSTS_MALFORMED_CONTENT: Kind = hsts(
    "10035-8",
    "Strict-Transport-Security Malformed Content (Non-compliant with Spec)",
    "A HTTP Strict Transport Security (HSTS) header was found, but it contains some content that was not expected (perhaps curly quotes), the expectation is that the content \
        be printable ASCII characters.",
    "Review the configuration of this control. Ensure that your web server, application server, load balancer, etc. is configured to set Strict-Transport-Security with \
        appropriate content.",
    &["https://datatracker.ietf.org/doc/html/rfc6797"],
);

pub static SERVER_NAMED: Kind = Kind {
    id: "10036-1",
    name: "Server Leaks its Webserver Application via \"Server\" HTTP Response Header Field",
    risk: Severity::Info,
    description: "The web/application server is leaking the application it uses as a webserver via the \"Server\" HTTP response header. Access to such information may facilitate \
        attackers identifying other vulnerabilities your web/application server is subject to. This information alone, i.e. without a version string, is not very dangerous for \
        the security of a server, nevertheless this information in the response header field is almost always useless and thus just an obsolete attacking vector.",
    ..SERVER_VERSION
};

pub static SERVER_VERSION: Kind = Kind {
    id: "10036-2",
    name: "Server Leaks Version Information via \"Server\" HTTP Response Header Field",
    risk: Severity::Low,
    confidence: Confidence::Certain,
    description: "The web/application server is leaking version information via the \"Server\" HTTP response header. Access to such information may facilitate attackers \
        identifying other vulnerabilities your web/application server is subject to.",
    solution: "Ensure that your web server, application server, load balancer, etc. is configured to suppress the \"Server\" header or provide generic details.",
    references: &[
        "https://httpd.apache.org/docs/current/mod/core.html#servertokens",
        "https://learn.microsoft.com/en-us/previous-versions/msp-n-p/ff648552(v=pandp.10)",
        "https://www.troyhunt.com/shhh-dont-let-your-response-headers/",
    ],
    cwe: 497,
    wasc: 13,
};

pub static POWERED_BY: Kind = Kind {
    id: "10037",
    name: "Server Leaks Information via \"X-Powered-By\" HTTP Response Header Field(s)",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The web/application server is leaking information via one or more \"X-Powered-By\" HTTP response headers. Access to such information may facilitate \
        attackers identifying other frameworks/components your web application is reliant upon and the vulnerabilities such components may be subject to.",
    solution: "Ensure that your web server, application server, load balancer, etc. is configured to suppress \"X-Powered-By\" headers.",
    references: &[
        "https://wstg.owasp.org/v4.2/4-Web_Application_Security_Testing/01-Information_Gathering/08-Fingerprint_Web_Application_Framework/",
        "https://www.troyhunt.com/shhh-dont-let-your-response-headers/",
    ],
    cwe: 497,
    wasc: 13,
};

pub static BACKEND_SERVER: Kind = Kind {
    id: "10039",
    name: "X-Backend-Server Header Information Leak",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The server is leaking information pertaining to backend systems (such as hostnames or IP addresses). Armed with this information an attacker may be able to \
        attack other systems or more directly/efficiently attack those systems.",
    solution: "Ensure that your web server, application server, load balancer, etc. is configured to suppress X-Backend-Server headers.",
    references: &[],
    cwe: 497,
    wasc: 13,
};

pub static CHROME_LOGGER: Kind = Kind {
    id: "10052",
    name: "X-ChromeLogger-Data (XCOLD) Header Information Leak",
    risk: Severity::Medium,
    confidence: Confidence::Certain,
    description: "The server is leaking information through the X-ChromeLogger-Data (or X-ChromePhp-Data) response header. The content of such headers can be customized by \
        the developer, however it is not uncommon to find: server file system locations, vhost declarations, etc.",
    solution: "Disable this functionality in Production when it might leak information that could be leveraged by an attacker. Alternatively ensure that use of the \
        functionality is tied to a strong authorization check and only available to administrators or support personnel for troubleshooting purposes not general users.",
    references: &["https://craig.is/writing/chrome-logger"],
    cwe: 532,
    wasc: 13,
};

pub static DEBUG_TOKEN: Kind = Kind {
    id: "10056",
    name: "X-Debug-Token Information Leak",
    risk: Severity::Low,
    confidence: Confidence::Certain,
    description: "The response contained an X-Debug-Token or X-Debug-Token-Link header. This indicates that Symfony's Profiler may be in use and exposing sensitive data.",
    solution: "Limit access to Symfony's Profiler, either via authentication/authorization or limiting inclusion of the header to specific clients (by IP, etc.).",
    references: &["https://symfony.com/doc/current/profiler.html", "https://symfony.com/blog/new-in-symfony-2-4-quicker-access-to-the-profiler-when-working-on-an-api"],
    cwe: 489,
    wasc: 13,
};

pub const DEBUG_TOKEN_OTHER: &str = "By accessing a URL in the form https://target_host/_profiler/token_value (i.e.: https://example.com/_profiler_/123ab4), you may gain \
    access to the profiler and further leaked information.";

pub static ASP_NET_VERSION: Kind = Kind {
    id: "10061",
    name: "X-AspNet-Version Response Header",
    risk: Severity::Low,
    confidence: Confidence::Certain,
    description: "Server leaks information via \"X-AspNet-Version\"/\"X-AspNetMvc-Version\" HTTP response header field(s).",
    solution: "Configure the server so it will not return those headers.",
    references: &["https://www.troyhunt.com/shhh-dont-let-your-response-headers/", "https://learn.microsoft.com/en-us/archive/blogs/varunm/remove-unwanted-http-response-headers"],
    cwe: 933,
    wasc: 14,
};

pub static PERMISSIONS_POLICY_MISSING: Kind = Kind {
    id: "10063-1",
    name: "Permissions Policy Header Not Set",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "Permissions Policy Header is an added layer of security that helps to restrict from unauthorized access or usage of browser/client features by web \
        resources. This policy ensures the user privacy by limiting or specifying the features of the browsers can be used by the web resources. Permissions Policy provides \
        a set of standard HTTP headers that allow website owners to limit which features of browsers can be used by the page such as camera, microphone, location, full \
        screen etc.",
    solution: "Ensure that your web server, application server, load balancer, etc. is configured to set the Permissions-Policy header.",
    references: &[
        "https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Permissions-Policy",
        "https://developer.chrome.com/blog/feature-policy/",
        "https://scotthelme.co.uk/a-new-security-header-feature-policy/",
        "https://w3c.github.io/webappsec-feature-policy/",
        "https://www.smashingmagazine.com/2018/12/feature-policy/",
    ],
    cwe: 693,
    wasc: 15,
};

pub static PERMISSIONS_POLICY_DEPRECATED: Kind = Kind {
    id: "10063-2",
    name: "Deprecated Feature Policy Header Set",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The header has now been renamed to Permissions-Policy.",
    solution: "Ensure that your web server, application server, load balancer, etc. is configured to set the Permissions-Policy header instead of the Feature-Policy header.",
    references: &[
        "https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Permissions-Policy",
        "https://scotthelme.co.uk/goodbye-feature-policy-and-hello-permissions-policy/",
    ],
    cwe: 16,
    wasc: 15,
};

const fn isolation(id: &'static str, name: &'static str, description: &'static str, solution: &'static str, references: &'static [&'static str]) -> Kind {
    Kind { id, name, risk: Severity::Low, confidence: Confidence::Firm, description, solution, references, cwe: 693, wasc: 14 }
}

pub static CORP: Kind = isolation(
    "90004-1",
    "Cross-Origin-Resource-Policy Header Missing or Invalid",
    "Cross-Origin-Resource-Policy header is an opt-in header designed to counter side-channels attacks like Spectre. Resource should be specifically set as shareable amongst \
        different origins.",
    "Ensure that the application/web server sets the Cross-Origin-Resource-Policy header appropriately, and that it sets the Cross-Origin-Resource-Policy header to \
        'same-origin' for all web pages.\n'same-site' is considered as less secured and should be avoided.\nIf resources must be shared, set the header to \
        'cross-origin'.\nIf possible, ensure that the end user uses a standards-compliant and modern web browser that supports the Cross-Origin-Resource-Policy header \
        (https://caniuse.com/mdn-http_headers_cross-origin-resource-policy).",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Cross-Origin-Embedder-Policy"],
);

pub static COEP: Kind = isolation(
    "90004-2",
    "Cross-Origin-Embedder-Policy Header Missing or Invalid",
    "Cross-Origin-Embedder-Policy header is a response header that prevents a document from loading any cross-origin resources that don't explicitly grant the document \
        permission (using CORP or CORS).",
    "Ensure that the application/web server sets the Cross-Origin-Embedder-Policy header appropriately, and that it sets the Cross-Origin-Embedder-Policy header to \
        'require-corp' for documents.\nIf possible, ensure that the end user uses a standards-compliant and modern web browser that supports the Cross-Origin-Embedder-Policy \
        header (https://caniuse.com/mdn-http_headers_cross-origin-embedder-policy).",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Cross-Origin-Embedder-Policy"],
);

pub static COOP: Kind = isolation(
    "90004-3",
    "Cross-Origin-Opener-Policy Header Missing or Invalid",
    "Cross-Origin-Opener-Policy header is a response header that allows a site to control if others included documents share the same browsing context. Sharing the same \
        browsing context with untrusted documents might lead to data leak.",
    "Ensure that the application/web server sets the Cross-Origin-Opener-Policy header appropriately, and that it sets the Cross-Origin-Opener-Policy header to 'same-origin' \
        for documents.\n'same-origin-allow-popups' is considered as less secured and should be avoided.\nIf possible, ensure that the end user uses a standards-compliant and \
        modern web browser that supports the Cross-Origin-Opener-Policy header (https://caniuse.com/mdn-http_headers_cross-origin-opener-policy).",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Cross-Origin-Opener-Policy"],
);

const fn fetch_metadata(id: &'static str, name: &'static str, description: &'static str, solution: &'static str, references: &'static [&'static str]) -> Kind {
    Kind { id, name, risk: Severity::Info, confidence: Confidence::Certain, description, solution, references, cwe: 352, wasc: 9 }
}

pub static FETCH_SITE_MISSING: Kind = fetch_metadata(
    "90005-1",
    "Sec-Fetch-Site Header is Missing",
    "Specifies the relationship between request initiator's origin and target's origin.",
    "Ensure that Sec-Fetch-Site header is included in request headers.",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Sec-Fetch-Site"],
);

pub static FETCH_MODE_MISSING: Kind = fetch_metadata(
    "90005-2",
    "Sec-Fetch-Mode Header is Missing",
    "Allows to differentiate between requests for navigating between HTML pages and requests for loading resources like images, audio etc.",
    "Ensure that Sec-Fetch-Mode header is included in request headers.",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Sec-Fetch-Mode"],
);

pub static FETCH_DEST_MISSING: Kind = fetch_metadata(
    "90005-3",
    "Sec-Fetch-Dest Header is Missing",
    "Specifies how and where the data would be used. For instance, if the value is audio, then the requested resource must be audio data and not any other type of resource.",
    "Ensure that Sec-Fetch-Dest header is included in request headers.",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Sec-Fetch-Dest"],
);

pub static FETCH_USER_MISSING: Kind = fetch_metadata(
    "90005-4",
    "Sec-Fetch-User Header is Missing",
    "Specifies if a navigation request was initiated by a user.",
    "Ensure that Sec-Fetch-User header is included in user initiated requests.",
    &["https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Sec-Fetch-User"],
);

pub static FETCH_SITE_INVALID: Kind = Kind {
    id: "90005-5",
    name: "Sec-Fetch-Site Header Has an Invalid Value",
    solution: "Sec-Fetch-Site header must have one of the following values: same-origin, same-site, cross-origin, or none.",
    ..FETCH_SITE_MISSING
};

pub static FETCH_MODE_INVALID: Kind = Kind {
    id: "90005-6",
    name: "Sec-Fetch-Mode Header Has an Invalid Value",
    solution: "Sec-Fetch-Mode header must have one of the following values: cors, no-cors, navigate, same-origin, or websocket.",
    ..FETCH_MODE_MISSING
};

pub static FETCH_DEST_INVALID: Kind = Kind {
    id: "90005-7",
    name: "Sec-Fetch-Dest Header Has an Invalid Value",
    solution: "Sec-Fetch-Dest header must have one of the following values: audio, audioworklet, document, embed, empty, font, frame, iframe, image, manifest, object, \
        paintworklet, report, script, serviceworker, sharedworker, style, track, video, worker, xslt.",
    ..FETCH_DEST_MISSING
};

pub static FETCH_USER_INVALID: Kind =
    Kind { id: "90005-8", name: "Sec-Fetch-User Header Has an Invalid Value", solution: "Sec-Fetch-User header must have the value set to ?1.", ..FETCH_USER_MISSING };
