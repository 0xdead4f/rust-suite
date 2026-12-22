//! The CA certificate actions beneath the proxy listeners: export, import and regenerate. The dialogs are the UI's.

use std::path::Path;

use super::{CertificateAuthority, CertificateAuthorityPair, ProxyServer};
use crate::core::{NetworkConfig, SuiteContext};

/// In the order of [`CertificateActions::LABELS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CertificateChoice {
    ExportCertificateDer,
    ExportKeyDer,
    ExportStore,
    ImportFiles,
    ImportStore,
}

impl CertificateChoice {
    pub const ALL: [CertificateChoice; 5] =
        [CertificateChoice::ExportCertificateDer, CertificateChoice::ExportKeyDer, CertificateChoice::ExportStore, CertificateChoice::ImportFiles, CertificateChoice::ImportStore];

    pub fn is_export(self) -> bool {
        matches!(self, CertificateChoice::ExportCertificateDer | CertificateChoice::ExportKeyDer | CertificateChoice::ExportStore)
    }

    /// The file name to suggest, and the word for what it holds.
    pub fn export_file(self) -> Option<(&'static str, &'static str)> {
        match self {
            CertificateChoice::ExportCertificateDer => Some(("rustsuite-ca.der", "certificate")),
            CertificateChoice::ExportKeyDer => Some(("rustsuite-ca-key.der", "private key")),
            CertificateChoice::ExportStore => Some(("rustsuite-ca.p12", "certificate and private key")),
            _ => None,
        }
    }
}

pub struct CertificateActions;

impl CertificateActions {
    pub const TITLE: &'static str = "CA Certificate";
    pub const LABELS: [&'static str; 5] = [
        "Certificate in DER format",
        "Private key in DER format",
        "Certificate and private key in PKCS#12 keystore",
        "Certificate and private key in DER format",
        "Certificate and private key from PKCS#12 keystore",
    ];
    pub const INTRO: &'static str = "You can export your certificate and key for use in other tools, or in another \
                                     installation of RustSuite. You can import a certificate and key to use in this \
                                     installation. You can also export the current certificate by visiting \
                                     http://rustsuite/cert in your browser.";
    pub const EXPORT_HEADING: &'static str = "Export";
    pub const IMPORT_HEADING: &'static str = "Import";
    pub const FIRST_PAGE_BUTTONS: [&'static str; 2] = ["Next", "Cancel"];
    pub const PAGE_BUTTONS: [&'static str; 2] = ["Next", "Back"];
    pub const STORE_PASSWORD_LABEL: &'static str = "Password for the keystore:";
    pub const SELECT_FILE: &'static str = "Select file ...";
    pub const CERTIFICATE_FILE_PROMPT: &'static str = "Select the file containing the CA certificate to import.";
    pub const KEY_FILE_PROMPT: &'static str = "Select the file containing the private key to import.";
    pub const STORE_FILE_PROMPT: &'static str = "Select the file containing the keystore to import, and the password for the keystore.";
    pub const PASSWORD_LABEL: &'static str = "Password:";
    pub const PASSWORD_REQUIRED: &'static str = "Password is required";
    pub const BOTH_FILES_REQUIRED: &'static str = "Both files are required";
    pub const FILE_REQUIRED: &'static str = "A file is required";
    pub const REGENERATE_TITLE: &'static str = "Regenerate CA certificate";
    pub const REGENERATE_CONFIRM: &'static str = "Generate a new CA certificate?\n\nEvery browser and tool that trusts \
                                                  the current certificate will stop trusting this proxy until the new \
                                                  certificate is installed.";

    pub fn export_bytes(ca: &CertificateAuthority, choice: CertificateChoice, password: &str) -> anyhow::Result<Vec<u8>> {
        match choice {
            CertificateChoice::ExportCertificateDer => ca.ca_certificate_der(),
            CertificateChoice::ExportKeyDer => ca.ca_key_der(),
            _ => ca.store_bytes(password),
        }
    }

    /// A key is readable by its owner only. Returns the message to show.
    pub fn export(ctx: &SuiteContext, out: &Path, what: &str, data: &[u8]) -> anyhow::Result<String> {
        if what == "certificate" {
            std::fs::write(out, data)?;
        } else {
            super::certificate_authority::write_private(out, data)?;
        }
        ctx.alert("proxy", &format!("exported the CA {what} to {}", out.display()));
        Ok(format!("The {what} was successfully exported."))
    }

    /// What to warn about, or `None` to go on.
    pub fn check_store_password(password: &str) -> Option<&'static str> {
        password.is_empty().then_some(Self::PASSWORD_REQUIRED)
    }

    pub fn check_files(cert: &str, key: &str) -> Option<&'static str> {
        (cert.trim().is_empty() || key.trim().is_empty()).then_some(Self::BOTH_FILES_REQUIRED)
    }

    pub fn check_store(file: &str, password: &str) -> Option<&'static str> {
        if file.trim().is_empty() {
            return Some(Self::FILE_REQUIRED);
        }
        Self::check_store_password(password)
    }

    /// Returns the message to show.
    pub fn import_files(ctx: &SuiteContext, ca: &CertificateAuthority, cert: &str, key: &str) -> anyhow::Result<String> {
        let pair = CertificateAuthority::read_files(Path::new(cert.trim()), Path::new(key.trim()))?;
        Self::adopt(ctx, ca, pair)
    }

    /// Returns the message to show.
    pub fn import_store(ctx: &SuiteContext, ca: &CertificateAuthority, file: &str, password: &str) -> anyhow::Result<String> {
        let pair = CertificateAuthority::read_store(Path::new(file.trim()), password)?;
        Self::adopt(ctx, ca, pair)
    }

    fn adopt(ctx: &SuiteContext, ca: &CertificateAuthority, pair: CertificateAuthorityPair) -> anyhow::Result<String> {
        let subject = NetworkConfig::certificate_names(&pair.cert.to_der()?).map(|n| n.0).unwrap_or_default();
        ca.adopt(pair)?;
        ctx.alert("proxy", &format!("imported a CA certificate: {subject}"));
        Ok("The CA certificate was successfully imported. The proxy uses it for new connections from now on.\nA \
            browser already open may need restarting."
            .into())
    }

    pub fn failure(choice: CertificateChoice, e: &anyhow::Error) -> String {
        format!("Failed to {} certificate: {e}", if choice.is_export() { "export" } else { "import" })
    }

    /// A new authority is made at the next start. Returns the message to show, or the warning when the store stays.
    pub fn regenerate(ctx: &SuiteContext, server: &ProxyServer) -> Result<String, String> {
        match crate::core::os::remove_file(server.ca().store_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("Could not remove the CA store: {e}")),
            _ => {
                ctx.alert("proxy", "deleted the CA store; a new authority is generated at the next start");
                Ok("The CA store has been removed. A new certificate is generated when RustSuite next starts and must \
                    then be trusted in your browser."
                    .into())
            }
        }
    }
}
