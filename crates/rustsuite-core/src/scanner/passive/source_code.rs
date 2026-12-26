//! The rule on source code: what a server should have run, and sent instead.

use std::sync::LazyLock;

use regex::bytes::{Regex, RegexBuilder};

use super::Rule;
use crate::scanner::{Confidence, Exchange, Hit, Kind, Maturity, Severity, Threshold};

pub static RULES: &[Rule] = &[Rule { id: 10099, name: "Source Code Disclosure", maturity: Maturity::Beta, check: source_code }];

static SOURCE_CODE: Kind = Kind {
    id: "10099",
    name: "Source Code Disclosure",
    risk: Severity::Medium,
    confidence: Confidence::Firm,
    description: "Application Source Code was disclosed by the web server.",
    solution: "Ensure that application Source Code is not available with alternative extensions, and ensure that source code is not present within other files or data deployed to the \
        web server, or served by the web server.",
    references: &["https://nhimg.org/twitter-breach"],
    cwe: 540,
    wasc: 13,
};

/// What gives each language away, tried in this order.
static LANGUAGES: &[(&str, &[&str])] = &[
    ("PHP", &[r"(?s)<\?php\s*.+?;\s*\?>", r"(?s)<\?=\s*.+?\s*\?>", r"\$_POST\s*\[", r"\$_GET\s*\[", r"(?s)<\?php\s*.+?;"]),
    (
        "JSP",
        &[
            r"(?s)<%@\s*page\s+.+?%>",
            r"(?s)<%@\s*include.+?%>",
            r"(?s)<%@\s*taglib.+?%>",
            r"(?s)<jsp:directive\.page.+?>",
            r"(?s)<jsp:directive\.include.+?>",
            r"(?s)<jsp:directive\.taglib.+?>",
        ],
    ),
    (
        "Servlet",
        &[
            r"import\s+javax\.servlet\.http\.HttpServlet\s*;",
            r"import\s+javax\.servlet\.http\.\*\s*;",
            r#"(?i)@WebServlet\s*\(\s*"/[a-z0-9]+"\s*\)"#,
            r"(?i)public\s+class\s+[a-z0-9]+\s+extends\s+(javax\.servlet\.http\.)?HttpServlet",
            r"(?i)public\s+void\s+doGet\s*\(\s*HttpServletRequest\s+[a-z0-9]+\s*,\s*HttpServletResponse\s+[a-z0-9]+\s*\)",
            r"(?i)public\s+void\s+doPost\s*\(\s*HttpServletRequest\s+[a-z0-9]+\s*,\s*HttpServletResponse\s+[a-z0-9]+\s*\)",
        ],
    ),
    (
        "Java",
        &[
            r"(?i)^package\s+[a-z0-9.]+;",
            r"(?i)^import\s+[a-z0-9.]+;",
            r"(?s)class\s+[a-z0-9]+\s*\{.+\}",
            r"public\s+static\s+void\s+main\s*\(\s*String\s+[a-z0-9]+\s*\[\s*\]\s*\)\s*\{",
            r"(?i)public\s+static\s+void\s+main\s*\(\s*String\s*\[\s*\]\s*[a-z0-9]+\s*\)\s*\{",
        ],
    ),
    (
        "ASP",
        &[
            r"(?i)On\s+Error\s+Resume\s+Next",
            r#"(?i)Server.CreateObject\s*\(\s*"[a-z0-9.]+"\s*\)"#,
            r#"(?i)Request.QueryString\s*\(\s*"[a-z0-9]+"\s*\)"#,
            r"(?i)If\s*\(\s*Err.Number\s*.+\)\s*Then",
            r#"(?i)<%@\s+LANGUAGE\s*=\s*"VBSCRIPT"\s*%>"#,
        ],
    ),
    (
        "ASP.NET",
        &[
            r"(?s)<%@\s+Page.*?%>",
            r#"<script\s+runat\s*=\s*""#,
            "(?s)<%Assembly.+?%>",
            "(?s)<%Control.+?%>",
            "(?s)<%Implements.+?%>",
            "(?s)<%MasterType.+?%>",
            "(?s)<%Master.+?%>",
            "(?s)<%Page.+?%>",
            "(?s)<%OutputCache.+?%>",
            "(?s)<%PreviousPageType.+?%>",
            "(?s)<%Reference.+?%>",
            "(?s)<%Register.+?%>",
            r#"(?s)@RenderPage\s*\(\s*".*?"\)"#,
            r"@RenderBody\s*\(\s*\)",
            r#"(?s)@RenderSection\s*\(\s*".+?"\s*\)"#,
            r#"(?s)Request\s*\[".+?"\]"#,
            r"@foreach\s*",
            r#"(?s)Database.Open\s*\(\s*""#,
            r#"(?s)db.Query\s*\(\s*""#,
            r"(?s)@switch\s*\(.+?\)\s*\{",
            r"^\s*<asp:Menu",
            r"^\s*<asp:TreeView",
            r"^\s*<asp:SiteMapPath",
        ],
    ),
    (
        "C#",
        &[
            r#"^<%@\s+Page\s+Language\s*=\s*"C#""#,
            r"^using\s+System\s*;",
            r"(?im)^namespace\s+[a-z.]+\s*\{",
            r"(?m)^static\s+void\s+Main\s*\(\s*string\s*\[\s*\]\s*[a-z0-9]+\s*\)",
            r"@for\s*\(\s*var\s+",
            r"@foreach\s*\(\s*var\s+",
        ],
    ),
    (
        "VB.NET",
        &[
            r"^Imports\s+System[a-zA-Z0-9.]*\s*$",
            r"(?im)^dim\s+[a-z0-9]+\s*=",
            r"(?i)@for\s+[a-z0-9]+\s*=\s*[0-9]+\s+to\s+[0-9]+",
            r"(?i)@for\s+each\s+[a-z0-9]+\s+in\s+",
            r"(?i)@Select\s+Case",
        ],
    ),
    (
        "SQL",
        &[
            r#"(?i)select\s+[a-z0-9., "'()*]+\s+from\s+[a-z0-9._, ]+"#,
            r"(?i)select\s+@@[a-z]+",
            r"(?i)insert\s+into\s+[a-z0-9._]+\s+values\s*\(",
            r"(?i)insert\s+into\s+[a-z0-9._]+\s*\([a-z0-9_, \t]+\)\s+values\s*\(",
            r"(?is)insert\s+[a-z0-9._]+\s+\(.+?\)\s+values\s*\(.+?\)",
            r"(?is)insert\s+[a-z0-9._]+\s+values\s*\(.+?\)",
            r"(?i)insert\s+[a-z0-9._]+\s+select\s+",
            r"(?i)update\s+[a-z0-9._]+\s+set\s+",
            r"(?i)update\s+[a-z0-9._]+\s+[a-z0-9_]+\s+set\s+",
            r"(?i)delete\s+from\s+[a-z0-9._]+(\s+where\s+)?",
            r"(?i)truncate\s+table\s+[a-z0-9._]+",
            r"(?i)create\s+database\s+[a-z0-9._]+",
            r"(?i)create\s+table\s+(if\s+not\s+exists\s+)?[a-z0-9._]+\s*\([^)]+\)",
            r"(?i)create\s+view\s+[a-z0-9._]+",
            r"(?i)create\s+index\s+[a-z0-9._]+\s+on\s+[a-z0-9._]+\s*\(",
            r"(?i)create\s+procedure\s+[a-z0-9._]+",
            r"(?i)create\s+function\s+[a-z0-9._]+",
            r"(?i)drop\s+database\s+[a-z0-9._]+",
            r"(?i)drop\s+table\s+[a-z0-9._]+",
            r"(?i)drop\s+view\s+[a-z0-9._]+",
            r"(?i)drop\s+index\s+[a-z0-9._]+",
            r"(?i)drop\s+procedure\s+[a-z0-9._]+",
            r"(?i)drop\s+function\s+[a-z0-9._]+",
            r"(?i)grant\s+[a-z]+\s+on\s+[a-z0-9._]+\s+to\s+",
            r"(?i)revoke\s+[a-z0-9 (),]+\s+on\s+",
        ],
    ),
    (
        "Perl",
        &[
            "^#!/usr/bin/perl",
            r"^use\s+strict\s*;\s*$",
            r"^use\s+warnings\s*;\s*$",
            r"^use\s+[A-Za-z:]+\s*;\s*$",
            r"(?i)foreach\s+my\s+\$[a-z0-9]+\s*\(",
            r"(?im)^\s*my\s+\$[a-z0-9]+\s*",
            r"(?im)^\s*my\s+%[a-z0-9]+\s*",
            r"(?im)^\s*my\s+@[a-z0-9]+\s*",
            r"(?i)@[a-z0-9]+\s+[a-z0-9]+\s*=\s*\(",
            r"(?i)\$#[a-z0-9]{4,}",
            r"(?i)\$[a-z0-9]+\s*\{'[a-z0-9]+'\}\s*=\s*",
            r#"die\s+".*?\$!.*?""#,
        ],
    ),
    (
        "Objective C",
        &[
            r"(?m)^#\s+import\s+<[a-zA-Z0-9/.]+>",
            r#"(?m)^#\s+import\s+"[a-zA-Z0-9/.]+""#,
            r"@interface\s*[a-zA-Z0-9]+\s*:\s*[a-zA-Z0-9]+\s*\{",
            r"@implementation\s+[a-z]",
            r"@interface\s+[a-zA-Z0-9]+\s*:\s*[a-zA-Z0-9]+\s*<[a-zA-Z0-9]+>",
            r"@protocol\s+[a-zA-Z0-9]+",
            r"@end\s*$",
            "@synthesize",
        ],
    ),
    (
        "C",
        &[
            r"#include\s+<[a-zA-Z0-9/]+\.h>",
            r#"#include\s+"[a-zA-Z0-9/]+\.h""#,
            r"#define\s+.+?\r?\n?$",
            r"#ifndef\s+.+?\r?\n?$",
            r"#endif\s*$",
            r"\s*char\s*\*\*\s*[a-zA-Z0-9_]+\s*;",
        ],
    ),
    ("C++", &[r"#include\s+<iostream\.h>", r"(?ims)^[a-z0-9]+::[a-z0-9]+\s*\(\s*\).*?\{.+?\}", r#"(std::)?cout\s*<<\s*".+?"\s*;"#]),
    ("Shell Script", &["^#!/bin/[a-z]*sh"]),
    ("Node.js", &[r"^#!/usr/bin/env\s+node"]),
    (
        "Python",
        &[
            r"#!/usr/bin/python.*\r?\n?$",
            r"#!/usr/bin/env\s+python",
            r"(?i)^\s*def\s+[a-z0-9]+\s*\(\s*[a-z0-9]+\s*\)\s*:",
            r"(?i)\s*for\s+[a-z0-9]+\s+in\s+[a-z0-9]+:",
            r"(?i)^\s*try\s*:",
            r"(?i)^\s*except\s*:",
            r"(?i)^\s*def\s+main\s*\(\s*\)\s*:",
        ],
    ),
    (
        "Ruby",
        &[
            r#"(?i)^\s*require\s+".+?"\s*$"#,
            r"(?i)^\s*describe\s+[a-z0-9:]+\s+do",
            r"(?i)^\s*class\s+[a-z0-9]+\s+<\s*[a-z0-9:]+",
            r"(?ims)^\s*def\s+[a-z0-9]+\s*.+?^\s*end\s*$",
            r"(?i)@@active\s*=\s*",
        ],
    ),
    (
        "Cold Fusion",
        &[
            "<cfoutput",
            "<cfset",
            "<cfexecute",
            "<cfexit",
            "<cfcomponent",
            "<cffunction",
            "<cfreturn",
            "<cfargument",
            "<cfscript",
            "<cfloop",
            "<cfquery",
            "<cfqueryparam",
            "<cfdump",
            "<cfif",
            "<cfelseif",
            "<cfelse",
            r"writeOutput\s*\(",
        ],
    ),
    (
        "ActiveVFP",
        &[
            r#"(?i)oRequest\.querystring\s*\(\s*"[a-z0-9]+"\s*\)"#,
            r"(?i)define\s+class\s+[a-z0-9]+\s+as\s+[a-z0-9]+",
            r"(?i)for\s+[a-z0-9]+\s*=\s*[0-9]+\s+to\s+[0-9]+.+?\s+endfor",
            r"(?is)do\s+while\s+.+?\s+enddo",
            r"(?is)if\s+.+?\s+endif",
            r"(?is)do\s+case\s+case\s+.+?\s+endcase",
            r"(?is)for\s+each\s+.+?\s+endfor",
        ],
    ),
    ("Pascal", &[r"(?ims)^program\s+[a-z0-9]+;.*?begin.+?end"]),
    ("ActionScript 3.0", &[r"(?is)package\s+[a-z0-9.]+\s*\{(.*import\s+[a-z0-9.]+\s*;)?.+\}"]),
];

/// On bytes, for classes that are ASCII only. Of the regex crate alone: `fancy_regex` gives up on a page of a megabyte where a
/// pattern looks around, and `^` and `$` do in what `JavaPattern` makes of them. `$` is the very end here, so a pattern that
/// ends before a last line end takes it along, and the evidence goes without.
static PATTERNS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    let compile = |re| RegexBuilder::new(re).unicode(false).crlf(true).build().expect("static pattern");
    LANGUAGES.iter().flat_map(|(language, all)| all.iter().map(move |re| (*language, compile(re)))).collect()
});

fn source_code(e: &Exchange, _: Threshold, hits: &mut Vec<Hit>) {
    if e.is_css() || e.is_javascript() || e.is_image() || e.is_font() || has_control_chars(e) {
        return;
    }
    let body = e.body().as_bytes();
    if let Some((language, found)) = PATTERNS.iter().find_map(|(language, re)| Some((language, re.find(body)?))) {
        let code = String::from_utf8_lossy(found.as_bytes());
        let described = |text: &str| format!("{text} - {language}").into();
        let hit = SOURCE_CODE.hit().evidence(code.trim_end_matches(['\r', '\n']));
        hits.push(Hit { name: described(SOURCE_CODE.name), description: described(SOURCE_CODE.description), ..hit });
    }
}

/// Whether the body has control characters that are not white space, as only what is not text does.
pub(super) fn has_control_chars(e: &Exchange) -> bool {
    e.body().chars().any(|c| matches!(c, '\0'..='\u{8}' | '\u{e}'..='\u{1b}' | '\u{7f}'..='\u{9f}'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::passive::testing::hits;

    /// The name and the evidence of what there is at `path`.
    fn found(path: &str, content_type: &str, body: &str) -> Vec<(String, String)> {
        let content_type = if content_type.is_empty() { String::new() } else { format!("Content-Type: {content_type}\n") };
        let hits = hits(&RULES[0], &format!("GET https://www.example.com{path} HTTP/1.1"), &format!("HTTP/1.1 200 OK\n{content_type}\n{body}"));
        hits.into_iter().map(|h| (h.name.into_owned(), h.evidence)).collect()
    }

    #[test]
    fn source_code_is_found_with_its_language() {
        let (sql, php) = ("insert into vulnerabilities values(", "<?php echo 'evils'; ?>");
        for (code, language, evidence) in [
            ("", "", ""),
            (php, "PHP", php),
            ("<?=something; ?>", "PHP", "<?=something; ?>"),
            (sql, "SQL", sql),
            (&format!("{sql}{php}"), "PHP", php),
            ("<?=#:\u{e6}\u{b4}\u{8a}\u{8f}D\u{fc}?>", "", ""),
        ] {
            let expected = (!language.is_empty()).then(|| (format!("Source Code Disclosure - {language}"), evidence.to_string()));
            assert_eq!(found("/", "", &format!("<p>Innocent HTML</p>{code}<p>Innocent HTML</p>")), Vec::from_iter(expected), "{code}");
        }
        let hit = &hits(&RULES[0], "GET / HTTP/1.1", &format!("HTTP/1.1 200 OK\n\n{php}"))[0];
        assert_eq!((hit.description.as_ref(), hit.other.as_str()), ("Application Source Code was disclosed by the web server. - PHP", ""));
    }

    #[test]
    fn what_is_no_page_is_not_looked_at() {
        let paths = ["styles.css", "font.woff", "font.woff2", "font.ttf", "font.otf", "image.gif", "image.jpg", "image.png", "image.bmp"];
        let types = ["text/css", "application/javascript", "font/ttf", "font/otf", "font/woff", "font/woff2", "image/gif", "image/jpeg", "image/png", "image/bmp"];
        for (path, content_type) in paths.map(|path| (path, "")).into_iter().chain(types.map(|t| ("assets", t))) {
            for code in ["<?=something; ?>", "<?php echo 'evils'; ?>", "class a{ constructor(t,e)}"] {
                assert_eq!(found(&format!("/{path}"), content_type, code), [], "{path} {content_type}");
            }
        }
    }

    #[test]
    fn a_pattern_may_need_the_start_or_the_end_of_the_page_or_a_line() {
        for (code, language, evidence) in [
            ("import java.util.List;", "Java", "import java.util.List;"),
            ("<p>\nimport java.util.List;", "", ""),
            ("<p>\r\nnamespace a.b {", "C#", "namespace a.b {"),
            ("<p>namespace a.b {", "", ""),
            ("use strict ;\n\n", "Perl", "use strict ;"),
            ("x\n#define A 1\r\n", "C", "#define A 1"),
            ("#define A 1\nx", "", ""),
            ("x\n#!/usr/bin/python -u\n", "Python", "#!/usr/bin/python -u"),
            ("x\n  def a\n    1\n  end\ny", "Ruby", "  def a\n    1\n  end"),
            ("\\begin{document}", "", ""),
        ] {
            let expected = (!language.is_empty()).then(|| (format!("Source Code Disclosure - {language}"), evidence.to_string()));
            assert_eq!(found("/", "", code), Vec::from_iter(expected), "{code}");
        }
    }
}
