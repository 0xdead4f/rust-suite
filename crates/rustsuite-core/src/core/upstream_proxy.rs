use super::{HttpService, NetworkConfig};
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum UpstreamProxyType {
    #[default]
    Http,
    Socks,
}

impl UpstreamProxyType {
    pub fn values() -> &'static [UpstreamProxyType] {
        &[UpstreamProxyType::Http, UpstreamProxyType::Socks]
    }

    pub fn name(self) -> &'static str {
        match self {
            UpstreamProxyType::Http => "HTTP",
            UpstreamProxyType::Socks => "SOCKS",
        }
    }

    pub fn value_of(name: &str) -> Option<UpstreamProxyType> {
        Self::values().iter().copied().find(|t| t.name() == name)
    }
}

impl fmt::Display for UpstreamProxyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Routes destinations matching the host pattern through an HTTP (CONNECT) or SOCKS proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpstreamProxy {
    pub enabled: bool,
    pub kind: UpstreamProxyType,
    pub host: String,
    pub port: i32,
    pub user: String,
    pub pass: String,
    /// Empty matches every destination.
    pub host_pattern: String,
}

impl Default for UpstreamProxy {
    fn default() -> Self {
        UpstreamProxy { enabled: true, kind: UpstreamProxyType::Http, host: String::new(), port: 8080, user: String::new(), pass: String::new(), host_pattern: String::new() }
    }
}

impl UpstreamProxy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn matches(&self, svc: &HttpService) -> bool {
        if !self.enabled || self.host.is_empty() {
            return false;
        }
        if self.host_pattern.trim().is_empty() {
            return true;
        }
        host_glob(&super::Bytes::trim(&self.host_pattern).to_lowercase(), &svc.host().to_lowercase())
    }
}

fn host_glob(pat: &str, host: &str) -> bool {
    if let Some(base) = pat.strip_prefix("*.") {
        return host == base || host.ends_with(&format!(".{base}"));
    }
    if pat.contains('*') {
        return NetworkConfig::host_matches(pat, host);
    }
    host.contains(pat)
}

impl fmt::Display for UpstreamProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{} {}:{}{}",
            if self.enabled { "" } else { "(off) " },
            self.kind,
            self.host,
            self.port,
            if self.host_pattern.trim().is_empty() { " [all]".to_string() } else { format!(" [{}]", self.host_pattern) }
        )
    }
}
