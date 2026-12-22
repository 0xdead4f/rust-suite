//! The TLS pass-through list: `host` or `host:port` destinations relayed untouched. `*` is a wildcard, a
//! leading `*.` also covers the bare domain, and no port means every port.

use crate::core::{Bytes, Settings};

pub struct TlsPassThrough;

impl TlsPassThrough {
    /// One entry per line.
    pub const LIST_KEY: &'static str = "proxy.tls.passthrough";
    /// Adds a host by itself when its client refuses the proxy's certificate.
    pub const AUTO_ADD_KEY: &'static str = "proxy.tls.passthrough.autoadd";

    pub fn entries(s: &Settings) -> Vec<String> {
        s.get(Self::LIST_KEY, "").split('\n').map(Bytes::trim).filter(|t| !t.is_empty()).map(str::to_string).collect()
    }

    pub fn set_entries(s: &Settings, entries: &[String]) {
        s.set(Self::LIST_KEY, &entries.join("\n"));
    }

    pub fn auto_add(s: &Settings) -> bool {
        s.get_bool(Self::AUTO_ADD_KEY, false)
    }

    /// False when an existing entry already covers it.
    pub fn add(s: &Settings, entry: &str) -> bool {
        let e = Self::normalise(entry);
        if e.is_empty() {
            return false;
        }
        let mut cur = Self::entries(s);
        if cur.iter().any(|c| c.eq_ignore_ascii_case(&e)) {
            return false;
        }
        cur.push(e);
        Self::set_entries(s, &cur);
        true
    }

    /// A pasted URL is reduced to its host and explicit port.
    pub fn normalise(entry: &str) -> String {
        let mut e = Bytes::trim(entry);
        if let Some(scheme) = e.find("://") {
            e = &e[scheme + 3..];
        }
        if let Some(slash) = e.find('/') {
            e = &e[..slash];
        }
        Bytes::trim(e).to_string()
    }

    pub fn matches(entries: &[String], host: &str, port: i32) -> bool {
        entries.iter().any(|e| Self::matches_entry(e, host, port))
    }

    pub fn matches_entry(entry: &str, host: &str, port: i32) -> bool {
        let e = Self::normalise(entry);
        if e.is_empty() {
            return false;
        }
        let mut pattern = e.as_str();
        // A trailing :digits is a port. A bracketed IPv6 literal keeps its colons.
        if let Some(colon) = e.rfind(':') {
            let digits = &e[colon + 1..];
            if colon > 0 && e.rfind(']').is_none_or(|b| colon > b) && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                if digits.parse::<i32>().ok() != Some(port) {
                    return false;
                }
                pattern = &e[..colon];
            }
        }
        let h = host.to_lowercase();
        let p = pattern.to_lowercase();
        if p.strip_prefix("*.").is_some_and(|bare| h == bare) {
            return true;
        }
        wildcard(&p, &h)
    }
}

fn wildcard(pattern: &str, text: &str) -> bool {
    let (pat, txt): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut p, mut t, mut star, mut mark) = (0, 0, None, 0);
    while t < txt.len() {
        if p < pat.len() && pat[p] == '*' {
            star = Some(p);
            p += 1;
            mark = t;
        } else if p < pat.len() && pat[p] == txt[t] {
            p += 1;
            t += 1;
        } else if let Some(s) = star {
            p = s + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == '*' {
        p += 1;
    }
    p == pat.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tls_passthrough_vectors() {
        for (entry, host, port, want) in [
            ("[::1]:8443", "::1", 8443, false),
            ("[::1]:8443", "[::1]", 8443, true),
            ("[::1]", "::1", 443, false),
            ("[::1]", "[::1]", 443, true),
            ("*", "", 1, true),
            ("*.Example.com", "WWW.example.COM", 443, true),
            ("a?c.test", "abc.test", 443, false),
            ("exa*le.com:44", "example.com", 44, true),
            ("host:99999999999", "host", 443, false),
            ("host:", "host:", 443, true),
        ] {
            assert_eq!(TlsPassThrough::matches_entry(entry, host, port), want, "{entry} {host} {port}");
        }
        assert_eq!(TlsPassThrough::normalise(" https://Pinned.example.com:8443/path "), "Pinned.example.com:8443");
    }
}
