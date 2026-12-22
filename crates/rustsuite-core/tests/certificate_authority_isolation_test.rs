//! The authority is per installation: a shipped one would hand every user the same private key.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use openssl::pkey::PKey;
use openssl::x509::X509;
use p12_keystore::{KeyStore, KeyStoreEntry, Pkcs12ImportPolicy};
use rustsuite_core::proxy::CertificateAuthority;

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("{prefix}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).expect("temp dir");
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// SHA-256 of the CA certificate's SubjectPublicKeyInfo.
fn key_fingerprint(ca: &CertificateAuthority) -> String {
    let cert = X509::from_der(&ca.ca_certificate_der().unwrap()).unwrap();
    let spki = cert.public_key().unwrap().public_key_to_der().unwrap();
    openssl::sha::sha256(&spki).iter().map(|b| format!("{b:02x}")).collect()
}

fn ca(dir: &Path) -> CertificateAuthority {
    CertificateAuthority::new(dir).expect("certificate authority")
}

#[test]
fn two_installations_never_share_a_private_key() {
    let (a, b) = (TempDir::new("ca-a"), TempDir::new("ca-b"));
    let fa = key_fingerprint(&ca(a.path()));
    let fb = key_fingerprint(&ca(b.path()));
    assert_ne!(fa, fb, "two fresh installations were given the same CA key");
}

#[test]
fn an_existing_authority_is_reused_not_replaced() {
    let dir = TempDir::new("ca-reuse");
    let first = key_fingerprint(&ca(dir.path()));
    let second = key_fingerprint(&ca(dir.path()));
    assert_eq!(second, first, "reopening replaced the authority, breaking every client that trusted it");
}

#[test]
fn the_key_is_readable_only_by_its_owner() {
    let dir = TempDir::new("ca-perms");
    let ca = ca(dir.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(ca.store_path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o040, 0, "the CA key is readable by the group");
        assert_eq!(mode & 0o004, 0, "the CA key is readable by everyone");
    }
    #[cfg(not(unix))]
    assert!(ca.store_path().exists(), "the store is written (its access list is set by icacls)");
}

#[test]
fn a_store_made_before_the_product_was_renamed_still_opens_and_keeps_its_authority() {
    let dir = TempDir::new("ca-renamed");
    let made = ca(dir.path());
    let before = key_fingerprint(&made);
    // Lock the same key and certificate the way the old name did.
    let data = std::fs::read(made.store_path()).unwrap();
    let ks = KeyStore::from_pkcs12(&data, "rustsuite", Pkcs12ImportPolicy::Strict).unwrap();
    let entry: KeyStoreEntry = ks.entry("ca").cloned().expect("the ca entry");
    let mut relocked = KeyStore::new();
    relocked.add_entry("ca", entry);
    std::fs::write(made.store_path(), relocked.writer("opentrap").write().unwrap()).unwrap();

    assert_eq!(key_fingerprint(&ca(dir.path())), before, "the old store opens with the same authority");
    let after = KeyStore::from_pkcs12(&std::fs::read(made.store_path()).unwrap(), "rustsuite", Pkcs12ImportPolicy::Strict).expect("locked with the new password");
    assert!(matches!(after.entry("ca"), Some(KeyStoreEntry::PrivateKeyChain(_))), "and is locked the new way from then on");
}

#[test]
fn a_store_that_cannot_be_read_is_set_aside_and_the_proxy_still_gets_an_authority() {
    let dir = TempDir::new("ca-broken");
    let first = ca(dir.path());
    // What the old import did: a plain certificate copied over the store.
    std::fs::write(dir.path().join("ca.p12"), first.ca_certificate_der().unwrap()).unwrap();
    let second = ca(dir.path());
    assert!(second.set_aside().is_some_and(Path::exists), "the unreadable file is kept under another name");
    assert_ne!(key_fingerprint(&first), key_fingerprint(&second), "a new authority was made");
    let third = ca(dir.path());
    assert!(third.set_aside().is_none(), "the next start reads the new store");
    assert_eq!(key_fingerprint(&third), key_fingerprint(&second), "and keeps that authority");
}

#[cfg(unix)]
#[test]
fn a_store_this_user_may_not_open_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("ca-locked");
    let store = ca(dir.path()).store_path().to_path_buf();
    let before = std::fs::read(&store).unwrap();
    std::fs::set_permissions(&store, PermissionsExt::from_mode(0o000)).unwrap();
    let opened = CertificateAuthority::new(dir.path());
    std::fs::set_permissions(&store, PermissionsExt::from_mode(0o600)).unwrap();
    let e = opened.err().expect("not replaced by a new authority").to_string();
    assert!(e.contains("ca.p12 could not be opened"), "{e}");
    assert_eq!(std::fs::read(&store).unwrap(), before);
}

#[test]
fn a_certificate_and_key_exported_from_one_installation_are_imported_into_another() {
    let (a, b) = (TempDir::new("ca-from"), TempDir::new("ca-to"));
    let (from, to) = (ca(a.path()), ca(b.path()));
    let (cert, key, store) = (a.path().join("c.der"), a.path().join("k.der"), a.path().join("s.p12"));
    std::fs::write(&cert, from.ca_certificate_der().unwrap()).unwrap();
    std::fs::write(&key, from.ca_key_der().unwrap()).unwrap();
    to.adopt(CertificateAuthority::read_files(&cert, &key).unwrap()).unwrap();
    assert_eq!(key_fingerprint(&to), key_fingerprint(&from), "DER certificate and key");
    assert_eq!(key_fingerprint(&ca(b.path())), key_fingerprint(&from), "kept at the next start");

    std::fs::write(&cert, X509::from_der(&from.ca_certificate_der().unwrap()).unwrap().to_pem().unwrap()).unwrap();
    let pkey = PKey::private_key_from_der(&from.ca_key_der().unwrap()).unwrap();
    for pem in [pkey.private_key_to_pem_pkcs8().unwrap(), pkey.rsa().unwrap().private_key_to_pem().unwrap(), b"text".to_vec()] {
        std::fs::write(&key, &pem).unwrap();
        let said = CertificateAuthority::read_files(&cert, &key).err().map(|e| e.to_string());
        assert_eq!(said.as_deref(), (pem == b"text").then_some("The key file is not an RSA private key."), "PEM key");
    }

    std::fs::write(&store, from.store_bytes("secret").unwrap()).unwrap();
    let c = TempDir::new("ca-to2");
    let other = ca(c.path());
    other.adopt(CertificateAuthority::read_store(&store, "secret").unwrap()).unwrap();
    assert_eq!(key_fingerprint(&other), key_fingerprint(&from), "PKCS#12 keystore");
    assert!(other.context_for("example.com", None).is_ok(), "and it signs for a host");
}

#[test]
fn a_wrong_file_is_refused_and_the_authority_in_use_stays() {
    let (a, b) = (TempDir::new("ca-x"), TempDir::new("ca-y"));
    let (mine, theirs) = (ca(a.path()), ca(b.path()));
    let before = key_fingerprint(&mine);
    let (cert, key, store) = (a.path().join("c.der"), a.path().join("k.der"), a.path().join("s.p12"));
    std::fs::write(&cert, theirs.ca_certificate_der().unwrap()).unwrap();
    std::fs::write(&key, mine.ca_key_der().unwrap()).unwrap();
    std::fs::write(&store, theirs.store_bytes("secret").unwrap()).unwrap();
    let said = [
        CertificateAuthority::read_store(&cert, "x").err().map(|e| e.to_string()),
        CertificateAuthority::read_files(&cert, &key).err().map(|e| e.to_string()),
        CertificateAuthority::read_store(&store, "wrong").err().map(|e| e.to_string()),
        CertificateAuthority::read_files(&key, &cert).err().map(|e| e.to_string()),
    ];
    assert_eq!(said[0].as_deref(), Some("The file is not a PKCS#12 keystore."), "a certificate given as a keystore");
    assert_eq!(said[1].as_deref(), Some("The private key does not belong to the certificate."), "a key of another certificate");
    assert_eq!(said[2].as_deref(), Some("The password is wrong."), "a wrong password");
    assert_eq!(said[3].as_deref(), Some("The certificate file is not an X.509 certificate."), "the two files the wrong way round");
    assert_eq!(key_fingerprint(&ca(a.path())), before, "the store on disk is untouched");
}
