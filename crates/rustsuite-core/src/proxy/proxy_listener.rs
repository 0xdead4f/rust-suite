//! Configuration of one listening port.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyListenerBind {
    #[default]
    Loopback,
    All,
    Specific,
}

/// How the server certificate shown to a TLS client is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProxyListenerCert {
    SelfSigned,
    #[default]
    PerHost,
    SpecificHostname,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyListener {
    pub running: bool,
    pub port: i32,
    pub bind: ProxyListenerBind,
    /// For [`ProxyListenerBind::Specific`].
    pub bind_address: String,
    pub redirect_host: String,
    pub redirect_port: i32,
    pub force_tls: bool,
    pub cert: ProxyListenerCert,
    /// For [`ProxyListenerCert::SpecificHostname`].
    pub cert_hostname: String,
    /// PKCS#12, for [`ProxyListenerCert::Custom`].
    pub cert_file: String,
    pub cert_password: String,
    /// Empty means the TLS library's defaults.
    pub tls_protocols: String,
    /// The port asked for, where another service had it and the listener moved to `port`.
    #[serde(skip)]
    pub moved_from: Option<i32>,
}

impl Default for ProxyListener {
    fn default() -> Self {
        Self::new(Self::DEFAULT_PORT)
    }
}

impl ProxyListener {
    pub const DEFAULT_PORT: i32 = 8080;

    pub fn new(port: i32) -> Self {
        ProxyListener {
            running: true,
            port,
            bind: ProxyListenerBind::Loopback,
            bind_address: String::new(),
            redirect_host: String::new(),
            redirect_port: 0,
            force_tls: false,
            cert: ProxyListenerCert::PerHost,
            cert_hostname: String::new(),
            cert_file: String::new(),
            cert_password: String::new(),
            tls_protocols: String::new(),
            moved_from: None,
        }
    }

    pub fn bind_host(&self) -> String {
        match self.bind {
            ProxyListenerBind::Loopback => "127.0.0.1".into(),
            ProxyListenerBind::All => "0.0.0.0".into(),
            ProxyListenerBind::Specific if self.bind_address.trim().is_empty() => "0.0.0.0".into(),
            ProxyListenerBind::Specific => self.bind_address.clone(),
        }
    }

    pub fn interface_label(&self) -> String {
        format!("{}:{}", self.bind_host(), self.port)
    }

    pub fn redirect_label(&self) -> String {
        if self.redirect_host.trim().is_empty() {
            return String::new();
        }
        if self.redirect_port > 0 { format!("{}:{}", self.redirect_host, self.redirect_port) } else { self.redirect_host.clone() }
    }

    pub fn cert_label(&self) -> String {
        match self.cert {
            ProxyListenerCert::SelfSigned => "Self-signed".into(),
            ProxyListenerCert::PerHost => "Per-host".into(),
            ProxyListenerCert::SpecificHostname if self.cert_hostname.trim().is_empty() => "Specific hostname".into(),
            ProxyListenerCert::SpecificHostname => self.cert_hostname.clone(),
            ProxyListenerCert::Custom => "Custom".into(),
        }
    }

    pub fn tls_label(&self) -> String {
        if self.tls_protocols.trim().is_empty() { "Default".into() } else { self.tls_protocols.clone() }
    }
}
