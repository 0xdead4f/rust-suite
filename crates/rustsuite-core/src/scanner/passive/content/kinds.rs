//! What the rules on the content of a page raise, and what there is to say about it.

use crate::scanner::{Confidence, Kind, Severity};

pub static CROSS_DOMAIN: Kind = Kind {
    id: "10098",
    name: "Cross-Domain Misconfiguration",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "Web browser data loading may be possible, due to a Cross Origin Resource Sharing (CORS) misconfiguration on the web server.",
    solution: "Ensure that sensitive data is not available in an unauthenticated manner (using IP address white-listing, for instance).\nConfigure the \
         \"Access-Control-Allow-Origin\" HTTP header to a more restrictive set of domains, or remove all CORS headers entirely, to allow the web browser to enforce the Same \
         Origin Policy (SOP) in a more restrictive manner.",
    references: &["https://vulncat.fortify.com/en/detail?category=HTML5&subcategory=Overly%20Permissive%20CORS%20Policy"],
    cwe: 264,
    wasc: 14,
};

pub static CROSS_DOMAIN_SCRIPT: Kind = Kind {
    id: "10017",
    name: "Cross-Domain JavaScript Source File Inclusion",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The page includes one or more script files from a third-party domain.",
    solution: "Ensure JavaScript source files are loaded from only trusted sources, and the sources can't be controlled by end users of the application.",
    references: &[],
    cwe: 829,
    wasc: 15,
};

pub static NO_INTEGRITY: Kind = Kind {
    id: "90003",
    name: "Sub Resource Integrity Attribute Missing",
    risk: Severity::Medium,
    confidence: Confidence::Certain,
    description: "The integrity attribute is missing on a script or link tag served by an external server. The integrity tag prevents an attacker who have gained access to this \
         server from injecting a malicious content.",
    solution: "Provide a valid integrity attribute to the tag.",
    references: &["https://developer.mozilla.org/en-US/docs/Web/Security/Defenses/Subresource_Integrity"],
    cwe: 345,
    wasc: 15,
};

pub static MIXED_CONTENT: Kind = Kind {
    id: "10040",
    name: "Secure Pages Include Mixed Content",
    risk: Severity::Low,
    confidence: Confidence::Firm,
    description: "The page includes mixed content, that is content accessed via HTTP instead of HTTPS.",
    solution: "A page that is available over SSL/TLS must be comprised completely of content which is transmitted over SSL/TLS.\nThe page must not contain any content that is \
         transmitted over unencrypted HTTP.\nThis includes content from third party sites.",
    references: &["https://cheatsheetseries.owasp.org/cheatsheets/Transport_Layer_Protection_Cheat_Sheet.html"],
    cwe: 311,
    wasc: 4,
};

pub static INSECURE_FORM_LOAD: Kind = Kind {
    id: "10041",
    name: "HTTP to HTTPS Insecure Transition in Form Post",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "This check looks for insecure HTTP pages that host HTTPS forms. The issue is that an insecure HTTP page can easily be hijacked through MITM and the secure HTTPS \
         form can be replaced or spoofed.",
    solution: "Use HTTPS for landing pages that host secure forms.",
    references: &[],
    cwe: 319,
    wasc: 15,
};

pub static INSECURE_FORM_POST: Kind = Kind {
    id: "10042",
    name: "HTTPS to HTTP Insecure Transition in Form Post",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "This check identifies secure HTTPS pages that host insecure HTTP forms. The issue is that a secure page is transitioning to an insecure page when data is \
         uploaded through a form. The user may think they're submitting data to a secure page when in fact they are not.",
    solution: "Ensure sensitive data is only sent over secured HTTPS channels.",
    references: &[],
    cwe: 319,
    wasc: 15,
};

pub static TABNABBING: Kind = Kind {
    id: "10108",
    name: "Reverse Tabnabbing",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "At least one link on this page is vulnerable to Reverse tabnabbing as it uses a target attribute without using both of the \"noopener\" and \"noreferrer\" \
         keywords in the \"rel\" attribute, which allows the target page to take control of this page.",
    solution: "Do not use a target attribute, or if you have to then also add the attribute: rel=\"noopener noreferrer\".",
    references: &[
        "https://community.owasp.org/attacks/Reverse_Tabnabbing",
        "https://dev.to/ben/the-targetblank-vulnerability-by-example",
        "https://mathiasbynens.github.io/rel-noopener/",
        "https://medium.com/@jitbit/target-blank-the-most-underestimated-vulnerability-ever-96e328301f4c",
    ],
    cwe: 1022,
    wasc: 0,
};

pub static POLYFILL_SOURCE: Kind = Kind {
    id: "10115-1",
    name: "Script Served From Malicious Domain (polyfill)",
    risk: Severity::High,
    confidence: Confidence::Certain,
    description: "The page includes one or more script files loaded from one of the 'polyfill' domains.\nThese are not associated with the polyfill.js library and are known to \
         serve malicious content.",
    solution: "Change all scripts to use a known good source based on their documentation.",
    references: &["https://sansec.io/research/polyfill-supply-chain-attack"],
    cwe: 829,
    wasc: 15,
};

pub static CHARSET_XML: Kind = Kind {
    id: "90011-4",
    name: "Charset Mismatch",
    risk: Severity::Info,
    confidence: Confidence::Tentative,
    description: "This check identifies responses where the HTTP Content-Type header declares a charset different from the charset defined by the body of the HTML or XML. When \
         there's a charset mismatch between the HTTP header and content body Web browsers can be forced into an undesirable content-sniffing mode to determine the content's \
         correct character set.\n\nAn attacker could manipulate content on the page to be interpreted in an encoding of their choice. For example, if an attacker can control \
         content at the beginning of the page, they could inject script using UTF-7 encoded text and manipulate some browsers into interpreting that text.",
    solution: "Force UTF-8 for all text content in both the HTTP header and meta tags in HTML or encoding declarations in XML.",
    references: &["https://code.google.com/archive/p/browsersec/wikis/Part2.wiki#Character_set_handling_and_detection"],
    cwe: 436,
    wasc: 15,
};

pub static NO_CSRF_TOKEN: Kind = Kind {
    id: "10202",
    name: "Absence of Anti-CSRF Tokens",
    risk: Severity::Medium,
    confidence: Confidence::Tentative,
    description: "No Anti-CSRF tokens were found in a HTML submission form.\nA cross-site request forgery is an attack that involves forcing a victim to send an HTTP request to a \
         target destination without their knowledge or intent in order to perform an action as the victim. The underlying cause is application functionality using predictable \
         URL/form actions in a repeatable way. The nature of the attack is that CSRF exploits the trust that a web site has for a user. By contrast, cross-site scripting (XSS) \
         exploits the trust that a user has for a web site. Like XSS, CSRF attacks are not necessarily cross-site, but they can be. Cross-site request forgery is also known as \
         CSRF, XSRF, one-click attack, session riding, confused deputy, and sea surf.\n\nCSRF attacks are effective in a number of situations, including:\n    * The victim has \
         an active session on the target site.\n    * The victim is authenticated via HTTP auth on the target site.\n    * The victim is on the same local network as the target \
         site.\n\nCSRF has primarily been used to perform an action against a target site using the victim's privileges, but recent techniques have been discovered to disclose \
         information by gaining access to the response. The risk of information disclosure is dramatically increased when the target site is vulnerable to XSS, because XSS can \
         be used as a platform for CSRF, allowing the attack to operate within the bounds of the same-origin policy.",
    solution: "Phase: Architecture and Design\nUse a vetted library or framework that does not allow this weakness to occur or provides constructs that make this weakness easier \
         to avoid.\nFor example, use anti-CSRF packages such as the OWASP CSRFGuard.\n\nPhase: Implementation\nEnsure that your application is free of cross-site scripting \
         issues, because most CSRF defenses can be bypassed using attacker-controlled script.\n\nPhase: Architecture and Design\nGenerate a unique nonce for each form, place \
         the nonce into the form, and verify the nonce upon receipt of the form. Be sure that the nonce is not predictable (CWE-330).\nNote that this can be bypassed using \
         XSS.\n\nIdentify especially dangerous operations. When the user performs a dangerous operation, send a separate confirmation request to ensure that the user intended \
         to perform that operation.\nNote that this can be bypassed using XSS.\n\nUse the ESAPI Session Management control.\nThis control includes a component for CSRF.\n\nDo \
         not use the GET method for any request that triggers a state change.\n\nPhase: Implementation\nCheck the HTTP Referer header to see if the request originated from an \
         expected page. This could break legitimate functionality, because users or proxies may have disabled sending the Referer for privacy reasons.",
    references: &["https://cheatsheetseries.owasp.org/cheatsheets/Cross-Site_Request_Forgery_Prevention_Cheat_Sheet.html", "https://cwe.mitre.org/data/definitions/352.html"],
    cwe: 352,
    wasc: 9,
};

pub static MODERN_APP: Kind = Kind {
    id: "10109",
    name: "Modern Web Application",
    risk: Severity::Info,
    confidence: Confidence::Firm,
    description: "The application appears to be a modern web application. A crawl may miss what its scripts load: browse it through the proxy as well.",
    solution: "This is for information: nothing has to change.",
    references: &[],
    cwe: 0,
    wasc: 0,
};

pub static CREDENTIALS_CAPTURED: Kind = Kind {
    id: "10105-1",
    name: "Authentication Credentials Captured",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "An insecure authentication mechanism is in use. This allows an attacker on the network access to the userid and password of the authenticated user. For Basic \
         Authentication, the attacker must merely monitor the network traffic until a Basic Authentication request is received, and then base64 decode the username and \
         password. For Digest Authentication, the attacker has access to the username, and possibly also the password, if the hash (including a nonce) can be successfully \
         cracked, or if a Man-In-The-Middle attack is mounted.\nThe attacker eavesdrops on the network until an authentication has completed.",
    solution: "Use HTTPS, and use a secure authentication mechanism that does not transmit the userid or password in an un-encrypted fashion. In particular, avoid use of the \
         Basic Authentication mechanism, since this trivial obfuscation mechanism is easily broken.",
    references: &["https://community.owasp.org/attacks/Brute_force_attack", "https://en.wikipedia.org/wiki/Digest_access_authentication"],
    cwe: 287,
    wasc: 1,
};

pub static WEAK_AUTHENTICATION: Kind = Kind {
    id: "10105-2",
    name: "Weak Authentication Method",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "HTTP basic or digest authentication has been used over an unsecured connection. The credentials can be read and then reused by someone with access to the \
         network.",
    solution: "Protect the connection using HTTPS or use a stronger authentication mechanism.",
    references: &["https://cheatsheetseries.owasp.org/cheatsheets/Authentication_Cheat_Sheet.html"],
    cwe: 326,
    wasc: 4,
};

pub static DANGEROUS_FUNCTION: Kind = Kind {
    id: "10110",
    name: "Dangerous JS Functions",
    risk: Severity::Low,
    confidence: Confidence::Tentative,
    description: "A dangerous JS function seems to be in use that would leave the site vulnerable.",
    solution: "See the references for security advice on the use of these functions.",
    references: &["https://v17.angular.io/guide/security"],
    cwe: 749,
    wasc: 0,
};

pub static PARAMETER_OVERRIDE: Kind = Kind {
    id: "10026",
    name: "HTTP Parameter Override",
    risk: Severity::Medium,
    confidence: Confidence::Tentative,
    description: "Unspecified form action: HTTP parameter override attack potentially possible. This is a known problem with Java Servlets but other platforms may also be \
         vulnerable.",
    solution: "All forms must specify the action URL.",
    references: &["https://download.oracle.com/javaee-archive/servlet-spec.java.net/jsr340-experts/att-0317/OnParameterPollutionAttacks.pdf"],
    cwe: 20,
    wasc: 20,
};

pub static POLYFILL_MENTION: Kind = Kind {
    id: "10115-2",
    confidence: Confidence::Tentative,
    description: "The page includes one or more script which appear to include a reference to one of the 'polyfill' domains.\nThese are not associated with the polyfill.js library \
         and are known to serve malicious content.\nYou should check to see if it is a safe reference (for example in a comment) or whether the script is loading content from that \
         domain.",
    ..POLYFILL_SOURCE
};

pub static CHARSET_META_TYPE: Kind = Kind { id: "90011-1", name: "Charset Mismatch (Header Versus Meta Content-Type Charset)", ..CHARSET_XML };
pub static CHARSET_META: Kind = Kind { id: "90011-2", name: "Charset Mismatch (Header Versus Meta Charset)", ..CHARSET_XML };
pub static CHARSET_METAS: Kind = Kind { id: "90011-3", name: "Charset Mismatch (Meta Charset Versus Meta Content-Type Charset)", ..CHARSET_XML };
