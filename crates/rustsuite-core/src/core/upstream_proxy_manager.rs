use super::{HttpService, ProxyProvider, Settings, UpstreamProxy, UpstreamProxyType, lenient_base64_decode, split_rows};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use parking_lot::{RwLock, RwLockWriteGuard};
use std::sync::Arc;

/// The upstream proxy rules, kept in the settings; the first that matches a destination applies.
pub struct UpstreamProxyManager {
    settings: Arc<Settings>,
    rules: RwLock<Vec<UpstreamProxy>>,
}

impl UpstreamProxyManager {
    pub const KEY: &'static str = "upstream.proxies";

    pub fn new(settings: Arc<Settings>) -> Self {
        let m = UpstreamProxyManager { settings, rules: RwLock::new(Vec::new()) };
        m.load();
        m
    }

    pub fn rules(&self) -> Vec<UpstreamProxy> {
        self.rules.read().clone()
    }

    /// Call [`save`](Self::save) after an edit.
    pub fn rules_mut(&self) -> RwLockWriteGuard<'_, Vec<UpstreamProxy>> {
        self.rules.write()
    }

    pub fn proxy_for(&self, svc: &HttpService) -> Option<UpstreamProxy> {
        self.rules.read().iter().find(|p| p.matches(svc)).cloned()
    }

    pub fn load(&self) {
        let mut rules = Vec::new();
        let raw = self.settings.get(Self::KEY, "");
        if !raw.is_empty() {
            for line in split_rows(&raw, "\n") {
                if line.trim().is_empty() {
                    continue;
                }
                let f = line.split('\t').collect::<Vec<_>>();
                if f.len() < 7 {
                    continue;
                }
                let (Some(kind), Some(port)) = (UpstreamProxyType::value_of(f[1]), f[3].parse::<i32>().ok()) else {
                    continue;
                };
                rules.push(UpstreamProxy {
                    enabled: f[0].eq_ignore_ascii_case("true"),
                    kind,
                    host: f[2].to_string(),
                    port,
                    user: dec(f[4]),
                    pass: dec(f[5]),
                    host_pattern: f[6].to_string(),
                });
            }
        }
        *self.rules.write() = rules;
    }

    pub fn save(&self) {
        let mut sb = String::new();
        for p in self.rules.read().iter() {
            sb.push_str(&format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\n", p.enabled, p.kind, p.host, p.port, enc(&p.user), enc(&p.pass), p.host_pattern));
        }
        self.settings.set(Self::KEY, &sb);
    }
}

impl ProxyProvider for UpstreamProxyManager {
    fn proxy_for(&self, svc: &HttpService) -> Option<UpstreamProxy> {
        UpstreamProxyManager::proxy_for(self, svc)
    }
}

// Base64, so a tab or newline in a credential cannot corrupt the record.
fn enc(s: &str) -> String {
    STANDARD.encode(s.as_bytes())
}

fn dec(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    lenient_base64_decode(s).map_or_else(String::new, |b| String::from_utf8_lossy(&b).into_owned())
}
