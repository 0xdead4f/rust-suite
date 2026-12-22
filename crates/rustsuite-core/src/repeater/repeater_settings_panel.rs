//! The settings every Repeater tab sends with, their defaults, and the texts of their settings page.

use crate::core::Settings;

/// A tab's own settings menu can override them for that tab.
pub struct RepeaterSettingsPanel;

/// The restore action takes `keys` back to their defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RepeaterSettingsBlock {
    pub title: &'static str,
    pub description: &'static str,
    pub keys: &'static [&'static str],
}

impl RepeaterSettingsPanel {
    pub const H1_REUSE: &'static str = "repeater.h1Reuse";
    pub const H2_REUSE: &'static str = "repeater.h2Reuse";
    pub const ALPN_OVERRIDE: &'static str = "repeater.alpnOverride";
    pub const UPDATE_LENGTH: &'static str = "repeater.updateContentLength";
    pub const UNPACK: &'static str = "repeater.unpack";
    pub const NORMALISE: &'static str = "repeater.normaliseLineEndings";
    pub const STRIP_CONNECTION: &'static str = "repeater.stripConnection";
    /// `never`, `onsite`, `inscope` or `always`.
    pub const FOLLOW: &'static str = "repeater.follow";
    pub const REDIRECT_COOKIES: &'static str = "repeater.redirectCookies";
    pub const REDIRECT_PROTOCOL: &'static str = "repeater.redirectProtocol";
    /// Seconds a streaming response is read for; 0 never gives up.
    pub const STREAM_TIMEOUT: &'static str = "repeater.streamTimeout";

    pub const FOLLOW_VALUES: [&'static str; 4] = ["never", "onsite", "inscope", "always"];
    pub const FOLLOW_LABELS: [&'static str; 4] = ["Never", "On-site only", "In-scope only", "Always"];

    /// In page order.
    pub const CHECKS: [(&'static str, &'static str); 9] = [
        (Self::H1_REUSE, "HTTP/1 connection reuse"),
        (Self::H2_REUSE, "HTTP/2 connection reuse"),
        (Self::ALPN_OVERRIDE, "Allow HTTP/2 ALPN override"),
        (Self::UPDATE_LENGTH, "Update content length"),
        (Self::UNPACK, "Unpack compressed responses"),
        (Self::NORMALISE, "Normalize HTTP/1 line endings"),
        (Self::STRIP_CONNECTION, "Strip Connection header over HTTP/2"),
        (Self::REDIRECT_COOKIES, "Process cookies in redirects"),
        (Self::REDIRECT_PROTOCOL, "Use selected protocol for cross-domain redirects"),
    ];
    pub const FOLLOW_CAPTION: &'static str = "Follow redirects";
    pub const TIMEOUT_LABEL: &'static str = "Streaming response timeout (seconds):";

    pub const BLOCKS: [RepeaterSettingsBlock; 4] = [
        RepeaterSettingsBlock {
            title: "Connections",
            description: "Use these settings to control how Repeater handles connection reuse, and whether it can send HTTP/2 requests even when the server doesn't advertise HTTP/2 support via ALPN.",
            keys: &[Self::H1_REUSE, Self::H2_REUSE, Self::ALPN_OVERRIDE],
        },
        RepeaterSettingsBlock {
            title: "Message modification",
            description: "Use these settings to tweak aspects of Repeater's behavior when sending or receiving messages.",
            keys: &[Self::UPDATE_LENGTH, Self::UNPACK, Self::NORMALISE, Self::STRIP_CONNECTION],
        },
        RepeaterSettingsBlock {
            title: "Redirects",
            description: "Use these settings to control how Repeater should handle redirection responses.",
            keys: &[Self::FOLLOW, Self::REDIRECT_COOKIES, Self::REDIRECT_PROTOCOL],
        },
        RepeaterSettingsBlock {
            title: "Streaming responses",
            description: "Use this setting to control how long Repeater keeps a streaming connection open. To turn off the timeout, set it to 0.",
            keys: &[Self::STREAM_TIMEOUT],
        },
    ];

    /// As the string the store would hold.
    pub fn default_of(key: &str) -> &'static str {
        match key {
            Self::H1_REUSE | Self::ALPN_OVERRIDE | Self::REDIRECT_COOKIES | Self::REDIRECT_PROTOCOL => "false",
            Self::FOLLOW => "never",
            Self::STREAM_TIMEOUT => "600",
            _ => "true",
        }
    }

    /// Removes the block's keys, so each reads as [`default_of`](Self::default_of) again.
    pub fn restore(settings: &Settings, block: &RepeaterSettingsBlock) {
        for key in block.keys {
            settings.remove(key);
        }
    }
}
