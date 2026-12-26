//! Rules on error messages: those of a platform that is being debugged, and those of an application that failed.

use std::sync::LazyLock;

use fancy_regex::Regex;
use memchr::memmem;

use super::kinds::*;
use super::{first, first_word, pattern};
use crate::scanner::passive::source_code::has_control_chars;
use crate::scanner::{Exchange, Hit, Severity, Threshold};

/// In lower case: they count in any.
const DEBUG: &[&str] = &[
    "error occurred while processing request",
    "internal server error",
    "test page for apache",
    "failed to open stream: http request failed!",
    "parse error: parse error, unexpected t_variable",
    "the script whose uid is",
    "php parse error",
    "php warning",
    "php error",
    "warning: cannot modify header information - headers already sent",
    "mysqli error is",
    "mysql error is",
    "404 sc_not_found",
    "asp.net_sessionid",
    "servlet error:",
    "under construction",
    "welcome to windows 2000 internet services",
    "welcome to iis 4.0",
    "warning: supplied argument is not a valid file-handle resource",
    "warning: division by zero in",
    "warning: safe mode restriction in effect.",
    "error message : error loading required libraries.",
    "fatal error: call to undefined function",
    "access denied for user",
    "incorrect syntax near",
    "unclosed quotation mark before the character string",
    "there seems to have been a problem with the",
    "customerrors mode",
    "this error page might contain sensitive information because asp.net",
];

/// What an application says when it fails, in its own case. The first of them that a page has is its evidence.
const MESSAGES: &[&str] = &[
    "Microsoft OLE DB Provider for ODBC Drivers",
    "Microsoft OLE DB Provider for SQL Server",
    "ODBC Microsoft Access Driver",
    "ODBC SQL Server Driver",
    "supplied argument is not a valid MySQL result",
    "Invalid parameter type",
    "You have an error in your SQL syntax",
    "Incorrect column name",
    "Can't find record in",
    "Unknown table",
    "Incorrect column specifier for column",
    "Column count doesn't match value count at row",
    "Unclosed quotation mark before the character string",
    "java.lang.NumberFormatException: For input string:",
    "): encountered SQLException [",
    "Unexpected end of command in statement [",
    "Invalid SQL:",
    "ERROR: parser: parse error at or near",
    "[ODBC Informix driver][Informix]",
    "[Microsoft][ODBC Microsoft Access 97 Driver]",
    "[SQL Server Driver][SQL Server]Line 1: Incorrect syntax near",
    "SQL command not properly ended",
    "unexpected end of SQL command",
    "Supplied argument is not a valid PostgreSQL result",
    "internal error [IBM][CLI Driver][DB2/6000]",
    "Error Occurred While Processing Request",
    "internal error",
    "A syntax error has occurred",
    "ADODB.Field error",
    "ASP.NET is configured to show verbose error messages",
    "ASP.NET_SessionId",
    "Active Server Pages error",
    "An illegal character has been found in the statement",
    r#"An unexpected token "END-OF-STATEMENT" was found"#,
    "Can't connect to local",
    "Custom Error Message",
    "DB2 Driver",
    "DB2 Error",
    "DB2 ODBC",
    "Disallowed Parent Path",
    "Error Diagnostic Information",
    "Error Message : Error loading required libraries.",
    "Error Report",
    "Error converting data type varchar to numeric",
    "Internal Server Error",
    "Invalid Path Character",
    "Invalid procedure call or argument",
    "Invision Power Board Database Error",
    "JDBC Driver",
    "JDBC Error",
    "JDBC MySQL",
    "JDBC Oracle",
    "JDBC SQL",
    "Microsoft VBScript compilation error",
    "Microsoft VBScript error",
    "MySQL Driver",
    "MySQL Error",
    "MySQL ODBC",
    "ODBC DB2",
    "ODBC Driver",
    "ODBC Error",
    "ODBC Oracle",
    "OLE/DB provider returned message",
    "Oracle DB2",
    "Oracle Driver",
    "Oracle Error",
    "Oracle ODBC",
    "PHP Error",
    "PHP Parse error",
    "PHP Warning",
    "Parent Directory",
    "Permission denied: 'GetObject'",
    "PostgreSQL query failed: ERROR: parser: parse error",
    "The script whose uid is",
    "Type mismatch",
    "Unable to jump to row",
    "Unterminated string constant",
    "Warning: Cannot modify header information - headers already sent",
    "Warning: Supplied argument is not a valid File-Handle resource in",
    "Warning: mysql_query()",
    "Warning: pg_connect(): Unable to connect to PostgreSQL server: FATAL",
    "data source=",
    "invalid query",
    "is not allowed to access",
    "mySQL error with query",
    "on MySQL result index",
    "server object error",
    "SyntaxError: Unexpected token",
];

const PATTERNS: &[&str] = &[
    r"(?i)Line\s\d+:\sIncorrect\ssyntax\snear\s'[^']*'",
    r"(?i)pg_query\(\)[:]*\squery\sfailed:\serror:\s",
    r"(?i)'[^']*'\sis\snull\sor\snot\san\sobject",
    r"(?i)ORA\-\d{4,5}:\s",
    r"(?i)Microsoft\sJET\sDatabase\sEngine\s\([^\)]*\)<br>Syntax\serror(.*)\sin\squery\sexpression\s'.*\.<br><b>.*,\sline\s\d+</b><br>",
    r"(?i)<h2>\s<i>Syntax\serror\s(\([^\)]*\))?(in\sstring)?\sin\squery\sexpression\s'[^\.]*\.</i>\s</h2></span>",
    r#"(?i)<font\sface=\"Arial\"\ssize=2>Syntax\serror\s(.*)?in\squery\sexpression\s'(.*)\.</font>"#,
    r"(?i)<b>Warning</b>:\s\spg_exec\(\)\s\[\<a\shref='function.pg\-exec\'\>function\.pg-exec\</a>\]\:\sQuery failed:\sERROR:\s\ssyntax error at or near \&quot\;\\\&quot; at character \d+ in\s<b>.*</b>",
    r"(?i)System\.Data\.OleDb\.OleDbException\:\sSyntax\serror\s\([^)]*?\)\sin\squery\sexpression\s.*",
    r"(?i)System\.Data\.OleDb\.OleDbException\:\sSyntax\serror\sin\sstring\sin\squery\sexpression\s",
    r#"<font style="COLOR: black; FONT: 8pt/11pt verdana">\s+(\[Macromedia\]\[SQLServer\sJDBC\sDriver\]\[SQLServer\]|Syntax\serror\sin\sstring\sin\squery\sexpression\s)"#,
    r"(?i)The Error Occurred in <b>(.*): line.*<\/b><br>",
    "(?i)The error occurred while processing.*Template: (.*) <br>.",
    r"(?i)The error occurred while processing.*in the template file (.*)\.<\/p><br>",
    r"(?i)<span><H1>Server\sError\sin\s'[^']*'\sApplication\.<hr\swidth=100%\ssize=1\scolor=silver></H1>",
    r"(?i)<title>Invalid\sfile\sname\sfor\smonitoring:\s'([^']*)'\.\sFile\snames\sfor\smonitoring\smust\shave\sabsolute\spaths\,\sand\sno\swildcards\.</title>",
    r"(?i)<b>(Warning|Fatal\serror|Parse\serror)</b>:\s+.*?\sin\s<b>.*?</b>\son\sline\s<b>\d*?</b><br\s/>",
    "(?:Unknown database '.*?')|(?:No database selected)|(?:Table '.*?' doesn't exist)|(?:You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near '.*?' at line .*?)",
    "Exception report.*message.*description.*exception.*note.*",
    "(?i)<head><title>JRun Servlet Error</title></head>",
    r"(?i)<h1>Servlet\sError:\s\w+?</h1>",
    r"(?i)Servlet\sError</title>",
];

pub fn debug_error(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    if e.is_text() && (threshold == Threshold::Low || !e.is_javascript()) {
        hits.extend(first_word(e.body(), DEBUG).map(|error| DEBUG_ERROR.hit().evidence(error)));
    }
}

pub fn application_error(e: &Exchange, threshold: Threshold, hits: &mut Vec<Hit>) {
    static COMPILED: LazyLock<Vec<Regex>> = LazyLock::new(|| PATTERNS.iter().map(|re| pattern(re, 0)).collect());
    if has_control_chars(e) {
        return;
    }
    if e.status() == 500 {
        if threshold != Threshold::High {
            hits.push(Hit { risk: Severity::Low, ..APPLICATION_ERROR.hit().evidence(e.response.start_line().trim()) });
        }
        return;
    }
    if e.status() == 404 || e.has_type(&["application/wasm"]) || threshold != Threshold::Low && (e.is_javascript() || e.is_css()) {
        return;
    }
    let body = e.body();
    let message = MESSAGES.iter().copied().find(|message| memmem::find(body.as_bytes(), message.as_bytes()).is_some());
    hits.extend(message.or_else(|| COMPILED.iter().find_map(|re| first(re, body))).map(|error| APPLICATION_ERROR.hit().evidence(error)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::Confidence;
    use crate::scanner::passive::Rule;
    use crate::scanner::passive::testing::hits_at;

    /// What the rule finds, and how bad it is.
    fn found(id: u32, threshold: Threshold, path: &str, response: &str) -> Vec<(String, Severity)> {
        let rule: &Rule = super::super::RULES.iter().find(|r| r.id == id).unwrap();
        let hits = hits_at(rule, threshold, &format!("GET https://www.example.com{path} HTTP/1.1"), response);
        assert!(hits.iter().all(|h| (h.confidence, h.kind.wasc) == (Confidence::Firm, 13)));
        hits.into_iter().map(|h| (h.evidence, h.risk)).collect()
    }

    #[test]
    fn debug_errors_are_found_in_any_case() {
        let (html, script) = ("text/html;charset=ISO-8859-1", "application/javascript");
        for (threshold, content_type, error, there) in [
            (Threshold::Medium, html, "Internal Server Error", true),
            (Threshold::Medium, html, "There seems to have been a problem with the", true),
            (Threshold::Medium, html, "This error page might contain sensitive information because ASP.NET", true),
            (Threshold::Medium, html, "PHP Error", true),
            (Threshold::Medium, html, "internal server error", true),
            (Threshold::Medium, html, "INTERNAL SERVER ERROR", true),
            (Threshold::Medium, html, "Error Management theory", false),
            (Threshold::Medium, html, "a subject can make two possible errors", false),
            (Threshold::Medium, html, "What to Do If You Get a 404", false),
            (Threshold::Medium, html, "500", false),
            (Threshold::Medium, html, "", false),
            (Threshold::Medium, "application/octet-stream;charset=ISO-8859-1", "Internal Server Error", false),
            (Threshold::High, script, "Internal Server Error", false),
            (Threshold::Medium, script, "Internal Server Error", false),
            (Threshold::Low, script, "Internal Server Error", true),
        ] {
            let found = found(10023, threshold, "/", &format!("HTTP/1.1 200 OK\nContent-Type: {content_type}\n\n<html>\u{130}{error}</html>"));
            assert_eq!(found, Vec::from_iter(there.then(|| (error.to_string(), Severity::Low))), "{error}");
        }
        assert_eq!(found(10023, Threshold::Medium, "/", "HTTP/1.1 200 OK\nContent-Type: text/html\n\n"), []);
    }

    #[test]
    fn an_application_error_is_found_by_status_or_message() {
        let (driver, near) = ("Microsoft OLE DB Provider for ODBC Drivers", "Line 1024: Incorrect syntax near 'login'");
        let page = |status: &str, body: &str| format!("HTTP/1.1 {status}\n\n<html><div>{body}</div></html>");
        for (threshold, response, error) in [
            (Threshold::Low, "HTTP/1.1 500\n\n".to_string(), Some(("HTTP/1.1 500", Severity::Low))),
            (Threshold::Medium, "HTTP/1.1 500\n\n".into(), Some(("HTTP/1.1 500", Severity::Low))),
            (Threshold::High, "HTTP/1.1 500\n\n".into(), None),
            (Threshold::Medium, page("404", driver), None),
            (Threshold::Medium, "HTTP/1.1 200\n\n".into(), None),
            (Threshold::Medium, page("200", "here a body with no evidence"), None),
            (Threshold::Medium, page("200", driver), Some((driver, Severity::Medium))),
            (Threshold::Medium, page("200", near), Some((near, Severity::Medium))),
            (
                Threshold::Medium,
                page("200", "SyntaxError: Unexpected token <br> in JSON at position 98<br> &nbsp; \n..."),
                Some(("SyntaxError: Unexpected token", Severity::Medium)),
            ),
            // In the order of the list, not of the page.
            (Threshold::Medium, page("200", &format!("{near} {driver}")), Some((driver, Severity::Medium))),
            (Threshold::Medium, page("200", &format!(":\u{e6}\u{b4}\u{8a}\u{8f}D\u{fc}{driver}")), None),
            (Threshold::Medium, format!("HTTP/1.1 200\nContent-Type: application/wasm\n\n{driver}"), None),
        ] {
            let found = found(90022, threshold, "/test/", &response);
            assert_eq!(found.iter().map(|(e, risk)| (e.as_str(), *risk)).collect::<Vec<_>>(), Vec::from_iter(error), "{response}");
        }
    }

    #[test]
    fn scripts_and_styles_are_only_looked_at_for_errors_at_a_low_threshold() {
        for (path, content_type) in [("/test/", "Content-Type: text/javascript\n"), ("/test/", "Content-Type: text/css\n"), ("/test.js", ""), ("/test.css", "")] {
            for (threshold, body, there) in [(Threshold::Medium, "PHP Error", false), (Threshold::Low, "PHP Error", true), (Threshold::Low, "Error", false)] {
                let found = found(90022, threshold, path, &format!("HTTP/1.1 200\n{content_type}\n{body}"));
                assert_eq!(found, Vec::from_iter(there.then(|| (body.to_string(), Severity::Medium))), "{path} {content_type}");
            }
        }
    }

    #[test]
    fn the_patterns_of_messages_find_what_they_are_for() {
        for error in [
            "pg_query(): query failed: ERROR: ",
            "'document.x' is null or not an object",
            "ORA-00933: ",
            "Microsoft JET Database Engine (0x80040E14)<br>Syntax error (missing operator) in query expression 'id = 1.<br><b>/a.asp, line 9</b><br>",
            "<h2> <i>Syntax error (missing operator) in query expression 'id = 1.</i> </h2></span>",
            "<font face=\"Arial\" size=2>Syntax error in query expression 'id = 1.</font>",
            "<b>Warning</b>:  pg_exec() [<a href='function.pg-exec'>function.pg-exec</a>]: Query failed: ERROR:  syntax error at or near &quot;\\&quot; at character 9 in <b>/a.php</b>",
            "System.Data.OleDb.OleDbException: Syntax error (missing operator) in query expression 'id = 1'.",
            "System.Data.OleDb.OleDbException: Syntax error in string in query expression ",
            "<font style=\"COLOR: black; FONT: 8pt/11pt verdana\"> Syntax error in string in query expression ",
            "The Error Occurred in <b>/a.cfm: line 9</b><br>",
            "The error occurred while processing an element. Template: /a.cfm <br>.",
            "The error occurred while processing an element in the template file /a.cfm.</p><br>",
            "<span><H1>Server Error in '/' Application.<hr width=100% size=1 color=silver></H1>",
            "<title>Invalid file name for monitoring: 'a'. File names for monitoring must have absolute paths, and no wildcards.</title>",
            "<b>Fatal error</b>:  Uncaught Error in <b>/a.php</b> on line <b>9</b><br />",
            "Table 'a.b' doesn't exist",
            "Exception report message a description b exception c note d",
            "<head><title>JRun Servlet Error</title></head>",
            "<h1>Servlet Error: x</h1>",
            "Servlet Error</title>",
        ] {
            assert_eq!(found(90022, Threshold::Medium, "/", &format!("HTTP/1.1 200\n\n<p>\n{error}\n")), [(error.to_string(), Severity::Medium)]);
        }
    }

    #[test]
    fn errors_as_servers_write_them_are_found() {
        for error in [
            "Line 1024: Incorrect syntax near 'login'",
            "pg_query(): Query failed: ERROR: column \"tom\" does not exist LINE 2: SET name=tom",
            "'it's a text' is null or not an object",
            "ORA-30625: method dispatch on NULL SELF argument is disallowed\nCause: A member method of a type is being invoked with a NULL SELF argument.",
            "Microsoft JET Database Engine (0x12345678)<br>Syntax error (missing operator) in query expression 'UserID ='.<br><b>/index.asp, line 51</b><br>",
            "<h2> <i>Syntax error (test) in query expression 'UserID ='.</i> </h2></span>",
            "<font face=\"Arial\" size=2>Syntax error (test) in query expression 'UserID ='.</font>",
            "PHP Warning:  pg_connect() [<a href='function.pg-connect'>function.pg-connect</a>]: Unable to connect to PostgreSQL server: could not connect to server",
            "System.Data.OleDb.OleDbException: Syntax error (missing operator) in query expression 'User ID = ? And Password = ?'",
            "System.Data.OleDb.OleDbException: Syntax error in string in query expression 'User ID = ? And Password = ?'",
            "<font style=\"COLOR: black; FONT: 8pt/11pt verdana\"> [Macromedia][SQLServer JDBC Driver][SQLServer]",
            "<font style=\"COLOR: black; FONT: 8pt/11pt verdana\"> Syntax error in string in query expression ",
            "The Error Occurred in <b>test: line42</b><br>",
            "The error occurred while processing an element (...) in the template: file X:\\XXX\\XXX.CFM. <br>.",
            "The error occurred while processing an element (...) in the template file <p>X:\\XXX\\XXX.CFM.</p><br>.",
            "<span><h1>Server Error in 'here some text' Application.<hr width=100% size=1 color=silver></h1>",
            "<title>Invalid file name for monitoring: 'c:\\xxx\\xxx'. File names for monitoring must have absolute paths, and no wildcards.</title>",
            "<b>warning</b>: some text in <b>some text</b> on line <b>1234</b><br />",
            "<b>fatal error</b>: some text in <b>some text</b> on line <b>1234</b><br />",
            "<b>parse error</b>: some text in <b>some text</b> on line <b>1234</b><br />",
            "Unknown database 'test'",
            "No database selected",
            "Table 'test' doesn't exist",
            "You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version for the right syntax to use near 'xxx' at line xxx",
            "Exception report.xxxmessage.xxxdescription.xxxexception.xxxnote.xxx",
            "<head><title>JRun Servlet Error</title></head>",
            "<h1>Servlet Error: test</h1>",
            "Servlet Error</title>",
        ] {
            let found = found(90022, Threshold::Medium, "/", &format!("HTTP/1.1 200\n\n<b>Some text before</b>{error}<b>Some text after</b>"));
            assert!(matches!(&found[..], [(_, Severity::Medium)]), "{error}: {found:?}");
        }
    }
}
