//! Command-line flags for the testing browser.

use crate::core::{Bytes, Settings};
use chrono::Local;
use std::path::{Path, PathBuf};

/// Relaxed flags make the browser send requests it would refuse by default, so the proxy sees them.
/// **Safety.** They take the browser's protections away: use them only with the isolated testing profile.
pub struct BrowserFlags;

/// Off in every testing browser: these change the scheme a navigation uses, and an upgrade to https fails
/// against an HTTP-only target.
const NAVIGATION_FEATURES: [&str; 5] = [
    "HttpsUpgrades",
    "HttpsFirstModeV2",
    "HttpsFirstBalancedMode",
    "HttpsFirstBalancedModeAutoEnable",
    // Just noise in a testing browser.
    "Translate",
];

/// Features that stop a request from being sent at all.
const BLOCKING_FEATURES: [&str; 6] = [
    // Blocks a public page from reaching a private or loopback address.
    "BlockInsecurePrivateNetworkRequests",
    "PrivateNetworkAccessSendPreflights",
    "PrivateNetworkAccessRespectPreflightResults",
    // Silently rewrites http sub-resources on an https page to https.
    "AutoupgradeMixedContent",
    // Opaque responses never reach script, so cross-origin reads look empty.
    "CrossOriginOpenerPolicy",
    "CrossOriginEmbedderPolicy",
];

pub(crate) fn user_home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

pub(crate) fn absolute_text(p: &Path) -> String {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().into_owned()
}

impl BrowserFlags {
    pub const RELAX_KEY: &'static str = "browser.relaxSecurity";

    pub const STORE_DATA: &'static str = "browser.storeData";
    pub const DATA_FOLDER: &'static str = "browser.dataFolder";
    pub const NO_SANDBOX: &'static str = "browser.noSandbox";
    pub const GPU: &'static str = "browser.gpu";
    pub const LOG: &'static str = "browser.log";
    pub const LOG_FOLDER: &'static str = "browser.logFolder";

    pub fn for_testing(relax_security: bool) -> Vec<String> {
        let mut out = Vec::new();
        let mut disable_features: Vec<&str> = NAVIGATION_FEATURES.to_vec();
        if relax_security {
            // Only honoured with a separate user-data-dir, which the launcher sets.
            out.push("--disable-web-security".to_string());
            out.push("--allow-running-insecure-content".to_string());
            // Reach a target whose certificate is broken and not the proxy CA's.
            out.push("--allow-insecure-localhost".to_string());
            // Routes that only exist behind window.open should be reachable.
            out.push("--disable-popup-blocking".to_string());
            // Keeps cross-origin frames in one renderer and debugging session.
            out.push("--disable-site-isolation-trials".to_string());
            disable_features.extend(BLOCKING_FEATURES);
        }
        out.push(format!("--disable-features={}", disable_features.join(",")));
        out
    }

    pub fn default_data_folder() -> String {
        user_home().join(".rustsuite").join("browser").display().to_string()
    }

    pub fn default_log_folder() -> String {
        user_home().join(".rustsuite").join("logs").join("browser").display().to_string()
    }

    pub fn stores_data(s: &Settings) -> bool {
        s.get_bool(Self::STORE_DATA, true)
    }

    pub fn data_folder(s: &Settings) -> PathBuf {
        let dir = Bytes::trim(&s.get(Self::DATA_FOLDER, "")).to_string();
        PathBuf::from(if dir.is_empty() { Self::default_data_folder() } else { dir })
    }

    pub fn from_settings(s: &Settings) -> Vec<String> {
        let mut out = Vec::new();
        if s.get_bool(Self::NO_SANDBOX, false) {
            out.push("--no-sandbox".to_string());
        }
        if !s.get_bool(Self::GPU, true) {
            out.push("--disable-gpu".to_string());
        }
        if s.get_bool(Self::LOG, false) {
            let dir = Bytes::trim(&s.get(Self::LOG_FOLDER, "")).to_string();
            let folder = PathBuf::from(if dir.is_empty() { Self::default_log_folder() } else { dir });
            if folder.is_dir() || std::fs::create_dir_all(&folder).is_ok() {
                let stamp = Local::now().format("%Y%m%d-%H%M%S");
                out.push("--enable-logging".to_string());
                out.push(format!("--log-file={}", absolute_text(&folder.join(format!("browser-{stamp}.log")))));
                out.push(format!("--log-net-log={}", absolute_text(&folder.join(format!("browser-{stamp}-network.json")))));
            }
        }
        out
    }

    pub fn describe(relax_security: bool) -> &'static str {
        if relax_security {
            "browser security relaxed: cross-origin reads, mixed content and private network requests are allowed so the proxy can observe them"
        } else {
            "browser security at default settings"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_folders_use_the_platform_separator() {
        let other = if cfg!(windows) { '/' } else { '\\' };
        for (f, tail) in [(BrowserFlags::default_data_folder(), ["browser"].as_slice()), (BrowserFlags::default_log_folder(), &["logs", "browser"])] {
            assert!(!f.contains(other), "{f}");
            assert_eq!(Path::new(&f), tail.iter().fold(user_home().join(".rustsuite"), |p, c| p.join(c)));
        }
    }
}
