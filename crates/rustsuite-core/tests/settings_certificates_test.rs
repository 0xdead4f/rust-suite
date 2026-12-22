//! How the Custom CA certificates adder names a file, and the Server TLS certificate dialog's text.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustsuite_core::core::NetworkConfig;

fn certificate() -> rcgen::Certificate {
    let mut params = rcgen::CertificateParams::new(vec!["example.com".to_string(), "127.0.0.1".to_string()]).unwrap();
    params.distinguished_name.push(rcgen::DnType::OrganizationName, "RustSuite Tests");
    params.distinguished_name.push(rcgen::DnType::CommonName, "Test CA");
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
    params.self_signed(&key).unwrap()
}

#[test]
fn a_ca_file_is_named_by_its_subject_cn_in_pem_or_der_and_anything_else_is_refused() {
    let cert = certificate();
    let dir = std::env::temp_dir().join(format!("rustsuite-ca-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (pem, der, junk) = (dir.join("ca.pem"), dir.join("ca.der"), dir.join("junk.txt"));
    std::fs::write(&pem, cert.pem()).unwrap();
    std::fs::write(&der, cert.der().as_ref()).unwrap();
    std::fs::write(&junk, "not a certificate").unwrap();
    assert_eq!(NetworkConfig::ca_certificate_name(&pem.to_string_lossy()).unwrap(), "Test CA");
    assert_eq!(NetworkConfig::ca_certificate_name(&der.to_string_lossy()).unwrap(), "Test CA");
    assert!(NetworkConfig::ca_certificate_name(&junk.to_string_lossy()).is_err());
    assert!(NetworkConfig::ca_certificate_name(&dir.join("missing.pem").to_string_lossy()).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_stored_server_certificate_is_described_line_by_line() {
    let cert = certificate();
    let text = NetworkConfig::certificate_details(&STANDARD.encode(cert.der())).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    // rcgen writes the CN first; RFC 2253 lists the last RDN first.
    assert_eq!(lines.len(), 9, "{text}");
    assert_eq!(lines[0], "Subject:      O=RustSuite Tests,CN=Test CA");
    assert_eq!(lines[1], "Issuer:       O=RustSuite Tests,CN=Test CA");
    assert!(lines[2].starts_with("Serial:       ") && lines[2][14..].chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", lines[2]);
    assert!(lines[3].starts_with("Valid from:   ") && lines[4].starts_with("Valid to:     "));
    assert_eq!(lines[5], "Signature:    SHA256withECDSA");
    assert_eq!(lines[6], "Public key:   EC");
    assert_eq!(lines[7], "Alt names:    [[2, example.com], [7, 127.0.0.1]]");
    let fp = lines[8].strip_prefix("SHA-256:      ").unwrap();
    assert_eq!(fp.split(':').count(), 32);
    assert!(fp.chars().all(|c| c == ':' || c.is_ascii_digit() || c.is_ascii_uppercase()));
    assert!(NetworkConfig::certificate_details("not base64!").is_err());
}
