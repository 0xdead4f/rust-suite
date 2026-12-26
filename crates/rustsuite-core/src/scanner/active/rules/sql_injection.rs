//! SQL injection, found by the database errors a stray quote brings out. Ported from ZAP's active rule 40018, the
//! RDBMS-error-message part of it.

use std::sync::LazyLock;

use regex::Regex;

use super::super::{Attack, COMMON, Rule};
use super::util::show;
use crate::core::Param;
use crate::scanner::{Confidence, Kind, Maturity, Severity, Threshold};

pub static RULE: Rule = Rule { id: 40018, name: KIND.name, maturity: Maturity::Release, places: COMMON, scan };

static KIND: Kind = Kind {
    id: "40018",
    name: "SQL Injection",
    risk: Severity::High,
    confidence: Confidence::Firm,
    description: "SQL injection may be possible. The application seems to build an SQL statement from the request without keeping user input apart from the query, so that a crafted value changes what the statement does. A value ending in a single quote drew a database error from the server, which is a strong sign that the value reaches the database unescaped.",
    solution: "Do not build SQL statements by joining strings. Use parameterised queries (prepared statements) or stored procedures, so that user input is always data and never part of the statement. Keep database errors off the response, and give the account the application uses only the rights it needs.",
    references: &[
        "https://owasp.org/www-community/attacks/SQL_Injection",
        "https://cheatsheetseries.owasp.org/cheatsheets/SQL_Injection_Prevention_Cheat_Sheet.html",
        "https://cwe.mitre.org/data/definitions/89.html",
    ],
    cwe: 89,
    wasc: 19,
};

/// The database error messages, by the engine they come from. A match in the answer to a crafted value, where the plain answer
/// had none, says the value reached the database.
static ERRORS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        // MySQL / MariaDB
        r"SQL syntax.*?MySQL",
        r"Warning.*?\bmysqli?_",
        r"MySqlException",
        r"valid MySQL result",
        r"check the manual that (corresponds to|fits) your (MySQL|MariaDB) server version",
        // PostgreSQL
        r"PostgreSQL.*?ERROR",
        r"Warning.*?\bpg_",
        r"valid PostgreSQL result",
        r"PG::SyntaxError:",
        r"unterminated quoted string at or near",
        // Microsoft SQL Server
        r"Microsoft SQL (Server|Native Client) error",
        r"\bODBC SQL Server Driver\b",
        r"Unclosed quotation mark after the character string",
        r"System\.Data\.SqlClient\.SqlException",
        r"Incorrect syntax near",
        // Oracle
        r"\bORA-[0-9]{4,5}\b",
        r"Oracle error",
        r"quoted string not properly terminated",
        // SQLite
        r"SQLite/JDBCDriver",
        r"SQLite\.Exception",
        r"System\.Data\.SQLite\.SQLiteException",
        r"\[SQLITE_ERROR\]",
        r"sqlite3\.OperationalError:",
        // Generic
        r"Dynamic SQL Error",
        r"java\.sql\.SQL(Syntax)?Exception",
        r"com\.mysql\.jdbc",
        r"org\.postgresql\.util\.PSQLException",
    ]
    .into_iter()
    .filter_map(|pattern| Regex::new(&format!("(?i){pattern}")).ok())
    .collect()
});

/// The first database error in `body`, if any.
fn db_error(body: &str) -> Option<String> {
    ERRORS.iter().find_map(|re| re.find(body).map(|m| m.as_str().to_string()))
}

fn scan(attack: &Attack, param: &Param) {
    // An error already in the plain answer is no sign on its own.
    if db_error(attack.original().body()).is_some() {
        return;
    }
    // A low threshold tries the double quote too, which some string contexts need.
    let quotes: &[&str] = if attack.threshold() <= Threshold::Medium { &["'", "\""] } else { &["'"] };
    for quote in quotes {
        if attack.stopped() {
            return;
        }
        let payload = format!("{}{quote}", param.value());
        let Some(response) = attack.send(&attack.inject(param, &payload)) else { continue };
        if let Some(error) = db_error(response.body()) {
            let hit = KIND.hit().param(param.to_string()).evidence(error).other(format!("The value {} brought out a database error.", show(&payload)));
            attack.raise(hit, &response);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::testing::{Site, scan_one};
    use super::*;

    #[test]
    fn a_database_error_after_a_quote_is_sql_injection() {
        let site = Site::serve(|request| {
            let body = if request.contains("id=1%27") || request.contains("id=1\"") {
                "You have an error in your SQL syntax; check the manual that corresponds to your MySQL server version"
            } else {
                "<p>Item 1</p>"
            };
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        let found = scan_one(&site, &RULE, &format!("GET /item?id=1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].finding.title, "SQL Injection");
        assert_eq!(found[0].finding.severity, Severity::High);
    }

    #[test]
    fn a_page_that_never_errs_raises_nothing() {
        let site = Site::serve(|_| "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 11\r\n\r\n<p>Item 1</p>".replace("11", "13"));
        let found = scan_one(&site, &RULE, &format!("GET /item?id=1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn an_error_already_there_is_not_blamed_on_the_value() {
        let site = Site::serve(|_| {
            let body = "ORA-00933: SQL command not properly ended";
            format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        });
        let found = scan_one(&site, &RULE, &format!("GET /item?id=1 HTTP/1.1\nHost: {}:{}\n\n", site.host, site.port));
        assert!(found.is_empty(), "an error on the plain page is no proof: {found:?}");
    }
}
