use super::{Bytes, HttpClientResult, HttpMessage, HttpService, NetworkConfig, Settings, lenient_base64_decode, split_rows};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac};
use md5::{Digest, Md5};
use parking_lot::{Mutex, RwLock};
use rand::RngCore;
use regex::Regex;
use sha2::Sha256;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlatformLogin {
    pub kind: String,
    pub user: String,
    pub password: String,
    pub domain: String,
    pub workstation: String,
}

impl PlatformLogin {
    pub fn new(kind: &str, user: &str, password: &str, domain: &str, workstation: &str) -> Self {
        PlatformLogin { kind: kind.to_string(), user: user.to_string(), password: password.to_string(), domain: domain.to_string(), workstation: workstation.to_string() }
    }
}

/// Given the host and the schemes it offers; `None` when the user declines.
pub type PlatformPrompter = Arc<dyn Fn(&str, &str) -> Option<PlatformLogin> + Send + Sync>;

#[derive(Debug)]
pub struct PlatformAuthError(pub String);

impl std::fmt::Display for PlatformAuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlatformAuthError {}

/// Answers a 401 with the credentials configured for the host: Basic, Digest or NTLMv2.
pub struct PlatformAuth;

static SETTINGS: RwLock<Option<Arc<Settings>>> = RwLock::new(None);
static PROMPTER: RwLock<Option<PlatformPrompter>> = RwLock::new(None);
/// For the session only.
static PROMPTED: LazyLock<Mutex<HashMap<String, PlatformLogin>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static DECLINED: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));
/// One prompt at a time.
static PROMPTING: Mutex<()> = Mutex::new(());

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";
/// Unicode, request target, NTLM, always sign, extended session security.
const FLAGS: i32 = 0x00088205;

static PARAM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([A-Za-z0-9_-]+)[ \t\n\x0B\x0C\r]*=[ \t\n\x0B\x0C\r]*(?:"((?:[^"\\]|\\[^\n\r\x{85}\x{2028}\x{2029}])*)"|([^, \t\n\x0B\x0C\r]+))"#)
        .expect("digest parameter pattern")
});

impl PlatformAuth {
    pub const ON: &'static str = "auth.platform";
    pub const ROWS: &'static str = "auth.platform.rows";
    pub const PROMPT: &'static str = "auth.prompt";

    pub fn bind(s: Option<Arc<Settings>>) {
        *SETTINGS.write() = s;
        PROMPTED.lock().clear();
        DECLINED.lock().clear();
    }

    pub fn set_prompter(p: Option<PlatformPrompter>) {
        *PROMPTER.write() = p;
    }

    /// Rows are: enabled, host, type, username, password, domain, domain hostname.
    pub fn login_for(rows: &str, host: &str) -> Option<PlatformLogin> {
        for line in split_rows(rows, "\n") {
            let c = line.split('\t').collect::<Vec<_>>();
            if c.len() < 5 || c[0] == "false" || c[3].is_empty() {
                continue;
            }
            if !NetworkConfig::host_matches(c[1], host) {
                continue;
            }
            return Some(PlatformLogin::new(Bytes::trim(c[2]), c[3], c[4], if c.len() > 5 { Bytes::trim(c[5]) } else { "" }, if c.len() > 6 { Bytes::trim(c[6]) } else { "" }));
        }
        None
    }

    /// Lower case, in the order given.
    pub fn offered(response: &HttpMessage) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for h in response.headers("WWW-Authenticate") {
            let h = Bytes::trim(&h);
            let scheme = h.split([' ', '\t', '\n', '\x0B', '\x0C', '\r']).next().unwrap_or("").to_lowercase();
            if !scheme.is_empty() && !out.contains(&scheme) {
                out.push(scheme);
            }
        }
        out
    }

    /// The credentials' own scheme if the server offers it, else the strongest offered.
    pub fn choose(wanted: &str, offered: &[String]) -> Option<&'static str> {
        let w = wanted.to_lowercase();
        let has = |s: &str| offered.iter().any(|o| o == s);
        if w.starts_with("ntlm") && has("ntlm") {
            return Some("ntlm");
        }
        if w.starts_with("digest") && has("digest") {
            return Some("digest");
        }
        if w.starts_with("basic") && has("basic") {
            return Some("basic");
        }
        ["ntlm", "digest", "basic"].into_iter().find(|s| has(s))
    }

    /// For NTLM, `sender` must keep the connection between the two sends.
    pub fn answer(svc: &HttpService, request: &HttpMessage, first: HttpClientResult, sender: &mut dyn FnMut(HttpMessage) -> HttpClientResult) -> HttpClientResult {
        let Some(s) = SETTINGS.read().clone() else { return first };
        let Some(resp) = first.response.as_ref().filter(|_| first.ok()) else { return first };
        if !s.get_bool(Self::ON, true) || resp.status_code() != 401 {
            return first;
        }
        // Credentials already in the request are the tester's business.
        if request.header("Authorization").is_some() {
            return first;
        }
        let offered = Self::offered(resp);
        if offered.is_empty() {
            return first;
        }
        let host = svc.host();
        let mut login = Self::login_for(&s.get(Self::ROWS, ""), host);
        if login.is_none() {
            login = PROMPTED.lock().get(host).cloned();
        }
        if login.is_none() && s.get_bool(Self::PROMPT, false) {
            login = prompt(host, &offered);
        }
        let Some(login) = login else { return first };
        let Some(scheme) = Self::choose(&login.kind, &offered) else { return first };
        let r = match scheme {
            "basic" => Ok(sender(with(request, &format!("Basic {}", STANDARD.encode(format!("{}:{}", login.user, login.password).as_bytes()))))),
            "digest" => {
                let mut challenge = None;
                for h in resp.headers("WWW-Authenticate") {
                    let t = Bytes::trim(&h);
                    if t.to_lowercase().starts_with("digest") {
                        challenge = Some(t.chars().skip(6).collect::<String>());
                    }
                }
                let auth =
                    Self::digest(challenge.as_deref(), &request.method(), &request.request_target(), &login.user, &login.password, &Self::hex(&random(8)), 1, Some(request.body()));
                Ok(sender(with(request, &auth)))
            }
            _ => ntlm(request, &login, sender),
        };
        match r {
            Ok(r) => {
                if r.ok() && r.response.as_ref().is_some_and(|m| m.status_code() == 401) && PROMPTED.lock().remove(host).is_some() {
                    DECLINED.lock().remove(host);
                }
                r
            }
            Err(e) => {
                super::Debug::error(&format!("platform authentication to {host} failed"), Some(&e));
                first
            }
        }
    }

    // Digest (RFC 7616 and RFC 2617).

    #[allow(clippy::too_many_arguments)]
    pub fn digest(challenge: Option<&str>, method: &str, uri: &str, user: &str, password: &str, cnonce: &str, count: i32, body: Option<&[u8]>) -> String {
        let c = Self::params(challenge);
        let get = |k: &str| c.get(k).cloned();
        let realm = get("realm").unwrap_or_default();
        let nonce = get("nonce").unwrap_or_default();
        let opaque = get("opaque");
        let algorithm = get("algorithm").unwrap_or_else(|| "MD5".to_string());
        let sha256 = algorithm.to_uppercase().starts_with("SHA-256");
        let session = algorithm.to_lowercase().ends_with("-sess");
        let mut qop: Option<&str> = None;
        if let Some(q) = c.get("qop") {
            if split_rows(q, ",").iter().any(|x| Bytes::trim(x).eq_ignore_ascii_case("auth")) {
                qop = Some("auth");
            }
            if qop.is_none() && split_rows(q, ",").iter().any(|x| Bytes::trim(x).eq_ignore_ascii_case("auth-int")) {
                qop = Some("auth-int");
            }
        }
        let h = |text: &str| hash_hex(sha256, text.as_bytes());
        let nc = format!("{count:08x}");
        let mut ha1 = h(&format!("{user}:{realm}:{password}"));
        if session {
            ha1 = h(&format!("{ha1}:{nonce}:{cnonce}"));
        }
        let ha2 = if qop == Some("auth-int") { h(&format!("{method}:{uri}:{}", hash_hex(sha256, body.unwrap_or(&[])))) } else { h(&format!("{method}:{uri}")) };
        let response = match qop {
            None => h(&format!("{ha1}:{nonce}:{ha2}")),
            Some(q) => h(&format!("{ha1}:{nonce}:{nc}:{cnonce}:{q}:{ha2}")),
        };
        let mut sb = format!("Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{}\", response=\"{response}\"", quote(user), quote(&realm), quote(&nonce), quote(uri));
        if c.contains_key("algorithm") {
            sb.push_str(&format!(", algorithm={algorithm}"));
        }
        if let Some(o) = opaque {
            sb.push_str(&format!(", opaque=\"{}\"", quote(&o)));
        }
        if let Some(q) = qop {
            sb.push_str(&format!(", qop={q}, nc={nc}, cnonce=\"{cnonce}\""));
        }
        sb
    }

    /// Names are lower-cased; a later one replaces an earlier one.
    pub fn params(challenge: Option<&str>) -> HashMap<String, String> {
        let mut out = HashMap::new();
        let Some(challenge) = challenge else { return out };
        for m in PARAM.captures_iter(challenge) {
            let v = match m.get(2) {
                Some(q) => q.as_str().replace("\\\"", "\""),
                None => m.get(3).map_or("", |g| g.as_str()).to_string(),
            };
            out.insert(m[1].to_lowercase(), v);
        }
        out
    }

    pub fn hex(b: &[u8]) -> String {
        Bytes::to_hex(b)
    }

    // NTLMv2 (MS-NLMP).

    pub fn type1() -> Vec<u8> {
        let mut b = Vec::with_capacity(32);
        b.extend_from_slice(SIGNATURE);
        b.extend_from_slice(&1i32.to_le_bytes());
        b.extend_from_slice(&(FLAGS | 0x2).to_le_bytes());
        for _ in 0..2 {
            // domain, then workstation: none
            b.extend_from_slice(&0i16.to_le_bytes());
            b.extend_from_slice(&0i16.to_le_bytes());
            b.extend_from_slice(&32i32.to_le_bytes());
        }
        b
    }

    #[allow(clippy::too_many_arguments)]
    pub fn type3(
        type2: &[u8],
        user: &str,
        password: &str,
        domain: Option<&str>,
        workstation: Option<&str>,
        client_nonce: &[u8],
        now_millis: i64,
    ) -> Result<Vec<u8>, PlatformAuthError> {
        if type2.len() < 32 || i32_at(type2, 8) != 2 {
            return Err(PlatformAuthError("not an NTLM challenge".into()));
        }
        let server_challenge = &type2[24..32];
        let mut target_info: &[u8] = &[];
        if type2.len() >= 48 {
            let len = i32::from(u16::from_le_bytes([type2[40], type2[41]]));
            let off = i32_at(type2, 44);
            let end = off.wrapping_add(len);
            if len > 0 && off >= 0 && i64::from(end) <= type2.len() as i64 {
                if end < off {
                    return Err(PlatformAuthError(format!("{off} > {end}")));
                }
                target_info = &type2[off as usize..end as usize];
            }
        }
        // The server's own clock, when it sends it.
        let time = match av_pair(target_info, 7) {
            Some(t) if t.len() == 8 => t.to_vec(),
            _ => now_millis.wrapping_add(11_644_473_600_000).wrapping_mul(10_000).to_le_bytes().to_vec(),
        };
        let v2 = Self::ntlmv2_hash(user, password, domain);
        let mut blob = vec![1u8, 1, 0, 0, 0, 0, 0, 0];
        blob.extend_from_slice(&time);
        blob.extend_from_slice(client_nonce);
        blob.extend_from_slice(&[0; 4]);
        blob.extend_from_slice(target_info);
        blob.extend_from_slice(&[0; 4]);
        let proof = hmac_md5(&v2, &[server_challenge, &blob].concat());
        let nt = [&proof[..], &blob].concat();
        let lm = [&hmac_md5(&v2, &[server_challenge, client_nonce].concat())[..], client_nonce].concat();

        let d = utf16(domain.unwrap_or(""));
        let u = utf16(user);
        let w = utf16(workstation.unwrap_or(""));
        let mut out = Vec::with_capacity(64 + lm.len() + nt.len() + d.len() + u.len() + w.len());
        out.extend_from_slice(SIGNATURE);
        out.extend_from_slice(&3i32.to_le_bytes());
        let mut at = 64;
        for len in [lm.len(), nt.len(), d.len(), u.len(), w.len()] {
            at = field(&mut out, len as i32, at);
        }
        field(&mut out, 0, at); // no session key
        out.extend_from_slice(&FLAGS.to_le_bytes());
        for part in [&lm, &nt, &d, &u, &w] {
            out.extend_from_slice(part);
        }
        Ok(out)
    }

    /// NTOWFv2.
    pub fn ntlmv2_hash(user: &str, password: &str, domain: Option<&str>) -> Vec<u8> {
        hmac_md5(&Self::md4(&utf16(password)), &utf16(&format!("{}{}", user.to_uppercase(), domain.unwrap_or(""))))
    }

    /// RFC 1320; no crypto crate here offers it, and NTLM is built on it.
    pub fn md4(message: &[u8]) -> Vec<u8> {
        let length = message.len();
        let padded = ((length + 8) / 64 + 1) * 64;
        let mut m = message.to_vec();
        m.resize(padded, 0);
        m[length] = 0x80;
        m[padded - 8..].copy_from_slice(&((length as i64).wrapping_mul(8)).to_le_bytes());
        let (mut a, mut b, mut c, mut d) = (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
        for block in m.as_chunks::<64>().0 {
            let x: Vec<u32> = block.as_chunks::<4>().0.iter().map(|w| u32::from_le_bytes(*w)).collect();
            let (aa, bb, cc, dd) = (a, b, c, d);
            for i in (0..16).step_by(4) {
                a = a.wrapping_add((b & c) | (!b & d)).wrapping_add(x[i]).rotate_left(3);
                d = d.wrapping_add((a & b) | (!a & c)).wrapping_add(x[i + 1]).rotate_left(7);
                c = c.wrapping_add((d & a) | (!d & b)).wrapping_add(x[i + 2]).rotate_left(11);
                b = b.wrapping_add((c & d) | (!c & a)).wrapping_add(x[i + 3]).rotate_left(19);
            }
            for i in 0..4 {
                a = a.wrapping_add((b & c) | (b & d) | (c & d)).wrapping_add(x[i]).wrapping_add(0x5a827999).rotate_left(3);
                d = d.wrapping_add((a & b) | (a & c) | (b & c)).wrapping_add(x[i + 4]).wrapping_add(0x5a827999).rotate_left(5);
                c = c.wrapping_add((d & a) | (d & b) | (a & b)).wrapping_add(x[i + 8]).wrapping_add(0x5a827999).rotate_left(9);
                b = b.wrapping_add((c & d) | (c & a) | (d & a)).wrapping_add(x[i + 12]).wrapping_add(0x5a827999).rotate_left(13);
            }
            for i in [0, 2, 1, 3] {
                a = a.wrapping_add(b ^ c ^ d).wrapping_add(x[i]).wrapping_add(0x6ed9eba1).rotate_left(3);
                d = d.wrapping_add(a ^ b ^ c).wrapping_add(x[i + 8]).wrapping_add(0x6ed9eba1).rotate_left(9);
                c = c.wrapping_add(d ^ a ^ b).wrapping_add(x[i + 4]).wrapping_add(0x6ed9eba1).rotate_left(11);
                b = b.wrapping_add(c ^ d ^ a).wrapping_add(x[i + 12]).wrapping_add(0x6ed9eba1).rotate_left(15);
            }
            a = a.wrapping_add(aa);
            b = b.wrapping_add(bb);
            c = c.wrapping_add(cc);
            d = d.wrapping_add(dd);
        }
        [a, b, c, d].iter().flat_map(|v| v.to_le_bytes()).collect()
    }
}

fn prompt(host: &str, offered: &[String]) -> Option<PlatformLogin> {
    let p = PROMPTER.read().clone()?;
    if DECLINED.lock().contains(host) {
        return None;
    }
    let _one_at_a_time = PROMPTING.lock();
    if let Some(known) = PROMPTED.lock().get(host).cloned() {
        return Some(known);
    }
    if DECLINED.lock().contains(host) {
        return None;
    }
    match p(host, &offered.join(", ")) {
        None => {
            DECLINED.lock().insert(host.to_string());
            None
        }
        Some(typed) => {
            PROMPTED.lock().insert(host.to_string(), typed.clone());
            Some(typed)
        }
    }
}

fn with(request: &HttpMessage, authorization: &str) -> HttpMessage {
    let mut m = request.copy();
    m.set_header("Authorization", authorization);
    m
}

fn quote(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn hash_hex(sha256: bool, data: &[u8]) -> String {
    if sha256 { Bytes::to_hex(&Sha256::digest(data)) } else { Bytes::to_hex(&Md5::digest(data)) }
}

fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    rand::rng().fill_bytes(&mut b);
    b
}

fn ntlm(request: &HttpMessage, login: &PlatformLogin, sender: &mut dyn FnMut(HttpMessage) -> HttpClientResult) -> Result<HttpClientResult, PlatformAuthError> {
    // The handshake belongs to one connection.
    let mut negotiate = with(request, &format!("NTLM {}", STANDARD.encode(PlatformAuth::type1())));
    negotiate.set_header("Connection", "keep-alive");
    let challenge = sender(negotiate);
    let Some(resp) = challenge.response.as_ref().filter(|m| challenge.ok() && m.status_code() == 401) else {
        return Ok(challenge);
    };
    let mut type2 = None;
    for h in resp.headers("WWW-Authenticate") {
        let v = Bytes::trim(&h);
        let head: String = v.chars().take(5).collect();
        if v.chars().count() > 5 && head.eq_ignore_ascii_case("NTLM ") {
            let token: String = v.chars().skip(5).collect();
            type2 = Some(lenient_base64_decode(Bytes::trim(&token)).ok_or_else(|| PlatformAuthError("Illegal base64 character in the NTLM challenge".into()))?);
        }
    }
    let Some(type2) = type2 else { return Ok(challenge) };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let t3 = PlatformAuth::type3(&type2, &login.user, &login.password, Some(&login.domain), Some(&login.workstation), &random(8), now)?;
    let mut authenticate = with(request, &format!("NTLM {}", STANDARD.encode(t3)));
    authenticate.set_header("Connection", "keep-alive");
    Ok(sender(authenticate))
}

fn i32_at(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn field(out: &mut Vec<u8>, length: i32, offset: i32) -> i32 {
    out.extend_from_slice(&(length as i16).to_le_bytes());
    out.extend_from_slice(&(length as i16).to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    offset + length
}

fn av_pair(info: &[u8], wanted: u16) -> Option<&[u8]> {
    let mut b = info;
    while b.len() >= 4 {
        let id = u16::from_le_bytes([b[0], b[1]]);
        let len = usize::from(u16::from_le_bytes([b[2], b[3]]));
        b = &b[4..];
        if id == 0 || len > b.len() {
            return None;
        }
        let (v, rest) = b.split_at(len);
        if id == wanted {
            return Some(v);
        }
        b = rest;
    }
    None
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn hmac_md5(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = <Hmac<Md5> as Mac>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}
