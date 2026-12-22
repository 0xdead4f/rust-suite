//! The proxy's certificate authority: made on first run, it mints a leaf certificate per host on demand.

use std::fs;
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{anyhow, bail};
use base64::Engine;
use indexmap::IndexMap;
use openssl::asn1::{Asn1Integer, Asn1Time, Asn1Type};
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkey::{Id, PKey, PKeyRef, Private};
use openssl::rsa::Rsa;
use openssl::ssl::{SslContext, SslMethod, SslVersion};
use openssl::x509::extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName, SubjectKeyIdentifier};
use openssl::x509::{X509, X509Builder, X509Name, X509NameBuilder};
use p12_keystore::error::Error as P12Error;
use p12_keystore::{Certificate, KeyStore, KeyStoreEntry, Pkcs12Archive, PrivateKey, PrivateKeyChain};
use parking_lot::{Mutex, RwLock};
use sha2::{Digest, Sha256};

use super::{ProxyListener, ProxyListenerCert};
use crate::core::{Bytes, os, string_hash};

const KEY_SIZE: u32 = 2048;
const PASSWORD: &str = "rustsuite";
/// A store from before the product was renamed still opens with this, and is then re-locked.
const OLD_PASSWORD: &str = "opentrap";
/// Bounded, so a long session through many hosts does not keep a context for each.
const MAX_CACHED_CONTEXTS: usize = 512;
const DAY_MS: i64 = 24 * 3600 * 1000;

/// Read from files and checked, not yet in use.
#[derive(Clone)]
pub struct CertificateAuthorityPair {
    pub cert: X509,
    pub key: PKey<Private>,
}

struct Authority {
    cert: X509,
    key: PKey<Private>,
}

pub struct CertificateAuthority {
    store_path: PathBuf,
    state: Mutex<Authority>,
    /// One key for every leaf: making RSA keys is the slow part of a first contact.
    leaf_key: PKey<Private>,
    cache: RwLock<IndexMap<String, Arc<SslContext>>>,
    set_aside: Option<PathBuf>,
    /// Lets TLS 1.0 and 1.1 and their ciphers through.
    legacy: AtomicBool,
}

impl CertificateAuthority {
    /// Opens `<dir>/ca.p12`, making it on first use.
    pub fn new(dir: &Path) -> anyhow::Result<CertificateAuthority> {
        fs::create_dir_all(dir)?;
        let store_path = dir.join("ca.p12");
        let mut set_aside = None;
        let (cert, key) = if !store_path.exists() {
            generate_ca(&store_path)?
        } else {
            match load_ca(&store_path) {
                Ok(pair) => pair,
                // Locked or not ours to read, which says nothing about what it holds.
                Err(e) if e.is::<io::Error>() => bail!("the CA store {} could not be opened: {e}", store_path.display()),
                Err(_) => {
                    // A damaged store would otherwise stop the proxy for good: keep it under another name
                    // and start anew.
                    let aside = dir.join(format!("ca.p12.unreadable-{}", now_millis()));
                    os::rename(&store_path, &aside)?;
                    let pair = generate_ca(&store_path)?;
                    set_aside = Some(aside);
                    pair
                }
            }
        };
        let leaf_key = PKey::from_rsa(Rsa::generate(KEY_SIZE)?)?;
        Ok(CertificateAuthority { store_path, state: Mutex::new(Authority { cert, key }), leaf_key, cache: RwLock::default(), set_aside, legacy: AtomicBool::new(true) })
    }

    /// Where an unreadable store was moved at start.
    pub fn set_aside(&self) -> Option<&Path> {
        self.set_aside.as_deref()
    }

    /// Contexts made from now on follow it.
    pub fn set_legacy_protocols(&self, on: bool) {
        self.legacy.store(on, Ordering::SeqCst);
    }

    /// DER or PEM.
    pub fn read_files(cert_file: &Path, key_file: &Path) -> anyhow::Result<CertificateAuthorityPair> {
        let cert = fs::read(cert_file)
            .ok()
            .and_then(|b| X509::from_der(&b).or_else(|_| X509::from_pem(&b)).ok())
            .ok_or_else(|| anyhow!("The certificate file is not an X.509 certificate."))?;
        let raw = fs::read(key_file).map_err(|_| anyhow!("{}", key_file.display()))?;
        let key = PKey::private_key_from_pkcs8(&raw)
            // With a passphrase given, even an empty one, OpenSSL never asks on the terminal.
            .or_else(|_| PKey::private_key_from_pem_passphrase(&raw, b""))
            .ok()
            .filter(|k| k.id() == Id::RSA)
            .ok_or_else(|| anyhow!("The key file is not an RSA private key."))?;
        checked(cert, key)
    }

    pub fn read_store(store: &Path, password: &str) -> anyhow::Result<CertificateAuthorityPair> {
        let entries = fs::read(store).map_err(|_| anyhow!("The file is not a PKCS#12 keystore.")).and_then(|data| {
            key_entries(&data, password).map_err(|e| match e {
                P12Error::MacError(_) | P12Error::UnpadError => anyhow!("The password is wrong."),
                _ => anyhow!("The file is not a PKCS#12 keystore."),
            })
        })?;
        for e in entries {
            let (Ok(cert), Ok(key)) = (X509::from_der(&e.chain[0]), PKey::private_key_from_pkcs8(&e.key)) else {
                continue;
            };
            return checked(cert, key);
        }
        bail!("The keystore holds no certificate with a private key.")
    }

    pub fn adopt(&self, pair: CertificateAuthorityPair) -> anyhow::Result<()> {
        let mut st = self.state.lock();
        save_ca(&self.store_path, &pair.cert, &pair.key)?;
        st.cert = pair.cert;
        st.key = pair.key;
        self.cache.write().clear();
        Ok(())
    }

    /// PKCS#8.
    pub fn ca_key_der(&self) -> anyhow::Result<Vec<u8>> {
        Ok(self.state.lock().key.private_key_to_pkcs8()?)
    }

    /// A PKCS#12 store locked with `password`.
    pub fn store_bytes(&self, password: &str) -> anyhow::Result<Vec<u8>> {
        let st = self.state.lock();
        let mut ks = KeyStore::new();
        ks.add_entry("cacert", key_chain(&st.cert, &st.key)?);
        Ok(ks.writer(password).write()?)
    }

    pub fn store_path(&self) -> &Path {
        &self.store_path
    }

    pub fn ca_certificate_der(&self) -> anyhow::Result<Vec<u8>> {
        Ok(self.state.lock().cert.to_der()?)
    }

    /// Base64 SHA-256 of the CA's SubjectPublicKeyInfo, for Chromium's `--ignore-certificate-errors-spki-list`,
    /// which then trusts leaves under this CA only.
    pub fn spki_fingerprint(&self) -> anyhow::Result<String> {
        let spki = self.state.lock().cert.public_key()?.public_key_to_der()?;
        Ok(base64::engine::general_purpose::STANDARD.encode(Sha256::digest(&spki)))
    }

    /// Per host with no listener given.
    pub fn context_for(&self, host: &str, cfg: Option<&ProxyListener>) -> anyhow::Result<Arc<SslContext>> {
        let key = Self::cache_key(host, cfg);
        if let Some(c) = self.cache.read().get(&key) {
            return Ok(c.clone());
        }
        let st = self.state.lock();
        if let Some(c) = self.cache.read().get(&key) {
            return Ok(c.clone());
        }
        let c = Arc::new(self.build(host, cfg, &st)?);
        let mut cache = self.cache.write();
        cache.insert(key, c.clone());
        if cache.len() > MAX_CACHED_CONTEXTS {
            cache.shift_remove_index(0);
        }
        Ok(c)
    }

    /// Keyed by the certificate the listener presents, not by host alone: a changed mode must not keep the old
    /// context.
    pub fn cache_key(host: &str, cfg: Option<&ProxyListener>) -> String {
        match cfg.map(|c| (c.cert, c)) {
            Some((ProxyListenerCert::SelfSigned, _)) => format!("self\u{0}{host}"),
            Some((ProxyListenerCert::SpecificHostname, c)) if !c.cert_hostname.trim().is_empty() => {
                format!("named\u{0}{}", c.cert_hostname)
            }
            Some((ProxyListenerCert::Custom, c)) => format!("custom\u{0}{}", c.cert_file),
            _ => format!("per-host\u{0}{host}"),
        }
    }

    fn build(&self, host: &str, cfg: Option<&ProxyListener>, st: &Authority) -> anyhow::Result<SslContext> {
        let mode = cfg.map_or(ProxyListenerCert::PerHost, |c| c.cert);
        if let (ProxyListenerCert::Custom, Some(cfg)) = (mode, cfg) {
            return self.custom_context(cfg);
        }
        let subject = match cfg {
            Some(c) if mode == ProxyListenerCert::SpecificHostname && !c.cert_hostname.trim().is_empty() => Bytes::trim(&c.cert_hostname),
            _ => host,
        };
        if mode == ProxyListenerCert::SelfSigned {
            // Stands alone: a client that trusts this CA still does not trust it.
            let leaf = self.mint(subject, None)?;
            self.context_of(Some((&leaf, &[], &self.leaf_key)))
        } else {
            let leaf = self.mint(subject, Some((&st.cert, &st.key)))?;
            self.context_of(Some((&leaf, std::slice::from_ref(&st.cert), &self.leaf_key)))
        }
    }

    fn custom_context(&self, cfg: &ProxyListener) -> anyhow::Result<SslContext> {
        if cfg.cert_file.trim().is_empty() {
            bail!("No certificate file is set for this listener.");
        }
        let data = fs::read(&cfg.cert_file).map_err(|_| anyhow!("{}", cfg.cert_file))?;
        let entries = key_entries(&data, &cfg.cert_password).map_err(|e| match e {
            P12Error::MacError(_) => anyhow!("keystore password was incorrect"),
            e => anyhow!("{e}"),
        })?;
        let Some(e) = entries.into_iter().next() else {
            // Nothing to present: the handshake fails.
            return self.context_of(None);
        };
        let key = PKey::private_key_from_pkcs8(&e.key)?;
        let chain = e.chain.iter().map(|d| X509::from_der(d)).collect::<Result<Vec<_>, _>>()?;
        self.context_of(Some((&chain[0], &chain[1..], &key)))
    }

    fn context_of(&self, identity: Option<(&X509, &[X509], &PKeyRef<Private>)>) -> anyhow::Result<SslContext> {
        let mut b = SslContext::builder(SslMethod::tls_server())?;
        if self.legacy.load(Ordering::SeqCst) {
            b.set_min_proto_version(None)?;
            b.set_security_level(0);
            b.set_cipher_list("DEFAULT:@SECLEVEL=0")?;
        } else {
            b.set_min_proto_version(Some(SslVersion::TLS1_2))?;
        }
        if let Some((leaf, chain, key)) = identity {
            b.set_certificate(leaf)?;
            for c in chain {
                b.add_extra_chain_cert(c.clone())?;
            }
            b.set_private_key(key)?;
            b.check_private_key()?;
        }
        Ok(b.build())
    }

    /// Signed by `issuer`, or by itself with none.
    fn mint(&self, host: &str, issuer: Option<(&X509, &PKey<Private>)>) -> anyhow::Result<X509> {
        let now = now_millis();
        let mut n = X509NameBuilder::new()?;
        n.append_entry_by_nid_with_type(Nid::COMMONNAME, &host.replace(',', ""), Asn1Type::UTF8STRING)?;
        n.append_entry_by_nid_with_type(Nid::ORGANIZATIONNAME, "RustSuite", Asn1Type::UTF8STRING)?;
        let subject = n.build();
        let mut b = X509Builder::new()?;
        b.set_version(2)?;
        let serial_number = serial(now + i64::from(string_hash(host)))?;
        b.set_serial_number(&serial_number)?;
        // The CA's own subject encoding, so the chain links byte for byte.
        b.set_issuer_name(issuer.map_or(&*subject, |(ca, _)| ca.subject_name()))?;
        b.set_subject_name(&subject)?;
        // Apple's verifier refuses a certificate that is valid for more than 825 days in all.
        let (not_before, not_after) = (Asn1Time::from_unix((now - DAY_MS).div_euclid(1000))?, Asn1Time::from_unix((now + 824 * DAY_MS).div_euclid(1000))?);
        b.set_not_before(&not_before)?;
        b.set_not_after(&not_after)?;
        b.set_pubkey(&self.leaf_key)?;
        b.append_extension(BasicConstraints::new().build()?)?;
        b.append_extension(KeyUsage::new().critical().digital_signature().key_encipherment().build()?)?;
        b.append_extension(ExtendedKeyUsage::new().server_auth().build()?)?;
        let mut san = SubjectAlternativeName::new();
        // A CONNECT target keeps the brackets and the zone of an IPv6 literal; the certificate names the bare address.
        match host.trim_matches(['[', ']']).split('%').next().unwrap_or_default().parse::<IpAddr>() {
            Ok(ip) => san.ip(&ip.to_string()),
            Err(_) => san.dns(host),
        };
        b.append_extension(san.build(&b.x509v3_context(None, None))?)?;
        b.sign(issuer.map_or(&self.leaf_key, |(_, k)| k), MessageDigest::sha256())?;
        Ok(b.build())
    }
}

/// Only its owner can read the file, from before the first byte is in it.
pub(crate) fn write_private(file: &Path, data: &[u8]) -> io::Result<()> {
    os::private_file(file)?.write_all(data)
}

fn now_millis() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn serial(v: i64) -> anyhow::Result<Asn1Integer> {
    Ok(BigNum::from_dec_str(&v.to_string())?.to_asn1_integer()?)
}

fn ca_name() -> anyhow::Result<X509Name> {
    let mut n = X509NameBuilder::new()?;
    n.append_entry_by_nid_with_type(Nid::COMMONNAME, "RustSuite Proxy CA", Asn1Type::UTF8STRING)?;
    n.append_entry_by_nid_with_type(Nid::ORGANIZATIONNAME, "RustSuite", Asn1Type::UTF8STRING)?;
    n.append_entry_by_nid_with_type(Nid::ORGANIZATIONALUNITNAME, "Certificate Authority", Asn1Type::UTF8STRING)?;
    Ok(n.build())
}

fn generate_ca(store: &Path) -> anyhow::Result<(X509, PKey<Private>)> {
    let key = PKey::from_rsa(Rsa::generate(KEY_SIZE)?)?;
    let name = ca_name()?;
    let now = now_millis();
    let mut b = X509Builder::new()?;
    b.set_version(2)?;
    let serial_number = serial(now)?;
    b.set_serial_number(&serial_number)?;
    b.set_issuer_name(&name)?;
    b.set_subject_name(&name)?;
    let (not_before, not_after) = (Asn1Time::from_unix((now - DAY_MS).div_euclid(1000))?, Asn1Time::from_unix((now + 3650 * DAY_MS).div_euclid(1000))?);
    b.set_not_before(&not_before)?;
    b.set_not_after(&not_after)?;
    b.set_pubkey(&key)?;
    b.append_extension(BasicConstraints::new().critical().ca().build()?)?;
    b.append_extension(KeyUsage::new().critical().key_cert_sign().crl_sign().digital_signature().build()?)?;
    let ski = SubjectKeyIdentifier::new().build(&b.x509v3_context(None, None))?;
    b.append_extension(ski)?;
    b.sign(&key, MessageDigest::sha256())?;
    let cert = b.build();
    save_ca(store, &cert, &key)?;
    Ok((cert, key))
}

/// Tries the old password too. With no "ca" entry a new authority is made.
fn load_ca(store: &Path) -> anyhow::Result<(X509, PKey<Private>)> {
    let data = fs::read(store)?;
    let (entries, old) = match key_entries(&data, PASSWORD) {
        Ok(e) => (e, false),
        Err(_) => (key_entries(&data, OLD_PASSWORD)?, true),
    };
    let Some(e) = entries.into_iter().find(|e| e.alias == "ca") else { return generate_ca(store) };
    let cert = X509::from_der(&e.chain[0])?;
    let key = PKey::private_key_from_pkcs8(&e.key)?;
    if old {
        save_ca(store, &cert, &key)?;
    }
    Ok((cert, key))
}

/// Written beside the store first, then moved over it, so a failed write leaves the old one whole.
fn save_ca(store: &Path, cert: &X509, key: &PKey<Private>) -> anyhow::Result<()> {
    let mut ks = KeyStore::new();
    ks.add_entry("ca", key_chain(cert, key)?);
    let data = ks.writer(PASSWORD).write()?;
    let fresh = store.with_file_name("ca.p12.new");
    write_private(&fresh, &data)?;
    os::replace_file(&fresh, store)?;
    Ok(())
}

/// The local key id ties the key to its certificate.
fn key_chain(cert: &X509, key: &PKey<Private>) -> anyhow::Result<KeyStoreEntry> {
    Ok(KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(
        format!("Time {}", now_millis()),
        PrivateKey::from_der(&key.private_key_to_pkcs8()?)?,
        [Certificate::from_der(&cert.to_der()?)?],
    )))
}

/// The alias is lower-cased; the chain is leaf first.
struct KeyEntry {
    alias: String,
    key: Vec<u8>,
    chain: Vec<Vec<u8>>,
}

/// In file order; a key's certificate is the one with the same local key id or name.
fn key_entries(data: &[u8], password: &str) -> Result<Vec<KeyEntry>, P12Error> {
    let archive = Pkcs12Archive::from_pkcs12(data, password)?;
    let mut out = Vec::new();
    for k in &archive.keys {
        let by_id = archive.certs.iter().find(|c| k.local_key_id.as_ref().is_some_and(|id| c.local_key_id.as_deref() == Some(id.as_ref())));
        let by_name = || archive.certs.iter().find(|c| k.friendly_name.is_some() && c.friendly_name == k.friendly_name);
        let Some(leaf) = by_id.or_else(by_name) else { continue };
        let mut chain = vec![leaf.cert.as_der().to_vec()];
        let mut cur = &leaf.cert;
        while cur.subject() != cur.issuer() {
            let Some(next) = archive.certs.iter().find(|c| c.cert.subject() == cur.issuer()) else { break };
            if chain.iter().any(|d| d == next.cert.as_der()) {
                break;
            }
            chain.push(next.cert.as_der().to_vec());
            cur = &next.cert;
        }
        let alias = k.friendly_name.as_deref().unwrap_or_default().to_lowercase();
        out.push(KeyEntry { alias, key: k.key.as_der().to_vec(), chain });
    }
    Ok(out)
}

/// Refuses what this proxy could not sign with.
fn checked(cert: X509, key: PKey<Private>) -> anyhow::Result<CertificateAuthorityPair> {
    let public = cert.public_key().ok().filter(|p| p.id() == Id::RSA);
    let (Some(public), Id::RSA) = (public, key.id()) else {
        bail!("Only an RSA certificate and key can be used.");
    };
    if public.rsa()?.n() != key.rsa()?.n() {
        bail!("The private key does not belong to the certificate.");
    }
    let der = cert.to_der()?;
    let ca = x509_parser::parse_x509_certificate(&der).ok().is_some_and(|(_, c)| matches!(c.basic_constraints(), Ok(Some(bc)) if bc.value.ca));
    if !ca {
        bail!("The certificate is not a CA certificate.");
    }
    Ok(CertificateAuthorityPair { cert, key })
}
