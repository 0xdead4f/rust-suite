//! What the rules on disclosures raise, in ZAP's words.

use crate::scanner::{Confidence, Kind, Severity};

pub static PRIVATE_ADDRESS: Kind = Kind {
    id: "2",
    name: "Private IP Disclosure",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "A private IP (such as 10.x.x.x, 172.x.x.x, 192.168.x.x) or an Amazon EC2 private hostname (for example, ip-10-0-56-78) has been found in the HTTP response body. \
        This information might be helpful for further attacks targeting internal systems.",
    solution: "Remove the private IP address from the HTTP response body. For comments, use JSP/ASP/PHP comment instead of HTML/JavaScript comment which can be seen by client \
        browsers.",
    references: &["https://datatracker.ietf.org/doc/html/rfc1918"],
    cwe: 497,
    wasc: 13,
};

pub static SESSION_IN_QUERY: Kind = Kind {
    id: "3-1",
    name: "Session ID in URL Rewrite",
    risk: Severity::Medium,
    confidence: Confidence::Certain,
    description: "URL rewrite is used to track user session ID. The session ID may be disclosed via cross-site referer header. In addition, the session ID might be stored in \
        browser history or server logs.",
    solution: "For secure content, put session ID in a cookie. To be even more secure consider using a combination of cookie and URL rewrite.",
    references: &["https://seclists.org/webappsec/2002/q4/111"],
    cwe: 598,
    wasc: 13,
};

pub static SESSION_IN_PATH: Kind = Kind { id: "3-2", ..SESSION_IN_QUERY };

/// Of low risk where the page itself did not come over HTTPS.
pub static SESSION_IN_REFERRER: Kind = Kind {
    id: "3-3",
    name: "Referer Exposes Session ID",
    confidence: Confidence::Firm,
    description: "A hyperlink pointing to another host name was found. As session ID URL rewrite is used, it may be disclosed in referer header to external hosts.",
    solution: "This is a risk if the session ID is sensitive and the hyperlink refers to an external or third party host. For secure content, put session ID in secured session \
        cookie.",
    ..SESSION_IN_QUERY
};

pub static BANNER: Kind = Kind {
    id: "10009",
    name: "In Page Banner Information Leak",
    risk: Severity::Low,
    confidence: Confidence::Certain,
    description: "The server returned a version banner string in the response content. Such information leaks may allow attackers to further target specific issues impacting the \
        product and version in use.",
    solution: "Configure the server to prevent such information leaks. For example:\nUnder Tomcat this is done via the \"server\" directive and implementation of custom error \
        pages.\nUnder Apache this is done via the \"ServerSignature\" and \"ServerTokens\" directives.",
    references: &["https://wstg.owasp.org/v4.1/4-Web_Application_Security_Testing/08-Testing_for_Error_Handling/"],
    cwe: 497,
    wasc: 13,
};

pub static DEBUG_ERROR: Kind = Kind {
    id: "10023",
    name: "Information Disclosure - Debug Error Messages",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The response appeared to contain common error messages returned by platforms such as ASP.NET, and Web-servers such as IIS and Apache. You can configure the list \
        of common debug messages.",
    solution: "Disable debugging messages before pushing to production.",
    references: &[],
    cwe: 1295,
    wasc: 13,
};

pub static SENSITIVE_URL: Kind = Kind {
    id: "10024",
    name: "Information Disclosure - Sensitive Information in URL",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "The request appeared to contain sensitive information leaked in the URL. This can violate PCI and most organizational compliance policies. You can configure the \
        list of strings for this check to add or remove values specific to your environment.",
    solution: "Do not pass sensitive information in URIs.",
    references: &[],
    cwe: 598,
    wasc: 13,
};

pub static SENSITIVE_REFERRER: Kind = Kind {
    id: "10025",
    name: "Information Disclosure - Sensitive Information in HTTP Referrer Header",
    description: "The HTTP header may have leaked a potentially sensitive parameter to another domain. This can violate PCI and most organizational compliance policies. You can \
        configure the list of strings for this check to add or remove values specific to your environment.",
    ..SENSITIVE_URL
};

pub static SUSPICIOUS_COMMENT: Kind = Kind {
    id: "10027",
    name: "Information Disclosure - Suspicious Comments",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "The response appears to contain suspicious comments which may help an attacker.",
    solution: "Remove all comments that return information that may help an attacker and fix any underlying problems they refer to.",
    references: &[],
    cwe: 615,
    wasc: 13,
};

pub static DIRECTORY_BROWSING: Kind = Kind {
    id: "10033",
    name: "Directory Browsing",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "It is possible to view a listing of the directory contents. Directory listings may reveal hidden scripts, include files, backup source files, etc., which can be \
        accessed to reveal sensitive information.",
    solution: "Configure the web server to disable directory browsing.",
    references: &["https://cwe.mitre.org/data/definitions/548.html"],
    cwe: 548,
    wasc: 16,
};

pub static BIG_REDIRECT: Kind = Kind {
    id: "10044-1",
    name: "Big Redirect Detected (Potential Sensitive Information Leak)",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The server has responded with a redirect that seems to provide a large response. This may indicate that although the server sent a redirect it also responded with \
        body content (which may include sensitive details, PII, etc.).",
    solution: "Ensure that no sensitive information is leaked via redirect responses. Redirect responses should have almost no content.",
    references: &[],
    cwe: 201,
    wasc: 13,
};

pub static REDIRECT_WITH_LINKS: Kind = Kind {
    id: "10044-2",
    name: "Multiple HREFs Redirect Detected (Potential Sensitive Information Leak)",
    description: "The server has responded with a redirect that seems to contain multiple links. This may indicate that although the server sent a redirect it also responded with \
        body content links (which may include sensitive details, PII, lead to admin panels, etc.).",
    ..BIG_REDIRECT
};

pub static APPLICATION_ERROR: Kind = Kind {
    id: "90022",
    name: "Application Error Disclosure",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "This page contains an error/warning message that may disclose sensitive information like the location of the file that produced the unhandled exception. This \
        information can be used to launch further attacks against the web application. The finding could be a false positive if the error message is found inside a documentation \
        page.",
    solution: "Review the source code of this page. Implement custom error pages. Consider implementing a mechanism to provide a unique error reference/identifier to the client \
        (browser) while logging the details on the server side and not exposing them to the user.",
    references: &[],
    cwe: 550,
    wasc: 13,
};

pub static FULL_PATH: Kind = Kind {
    id: "110009",
    name: "Full Path Disclosure",
    risk: Severity::Low,
    confidence: Confidence::Tentative,
    description: "The full path of files which might be sensitive has been exposed to the client.",
    solution: "Disable directory browsing in your web server. Refer to the web server documentation.",
    references: &["https://community.owasp.org/attacks/Full_Path_Disclosure"],
    cwe: 209,
    wasc: 13,
};
