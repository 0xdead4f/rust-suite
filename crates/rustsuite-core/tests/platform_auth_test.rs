//! The published test vectors, and a 401 answered end to end.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rustsuite_core::core::{HttpClient, HttpClientOptions, HttpMessage, HttpService, NetworkConfig, PlatformAuth, Settings, SuiteContext};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex")).collect()
}

fn i32_at(b: &[u8], at: usize) -> i32 {
    i32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

#[test]
fn md4_matches_rfc_1320() {
    assert!("31d6cfe0d16ae931b73c59d7e0c089c0" == PlatformAuth::hex(&PlatformAuth::md4(&[])), "the empty message");
    assert!("a448017aaf21d8525fc10ae87aa6729d" == PlatformAuth::hex(&PlatformAuth::md4(b"abc")), "abc");
    assert!(
        "e33b4ddc9c38f2199c3e7b164fcc0536" == PlatformAuth::hex(&PlatformAuth::md4(b"12345678901234567890123456789012345678901234567890123456789012345678901234567890")),
        "a message longer than one block"
    );
}

#[test]
fn the_ntlmv2_hash_and_response_match_ms_nlmp_4_2_4() {
    assert!("0c868a403bfd7a93a3001ef22ef02e3f" == PlatformAuth::hex(&PlatformAuth::ntlmv2_hash("User", "Password", Some("Domain"))), "NTOWFv2");
    // The specification's challenge: server challenge 0123456789abcdef, with its target information.
    let target_info = unhex(&("02000c0044006f006d00610069006e0001000c005300650072007600650072000000".to_string() + "0000"));
    let mut t2 = Vec::with_capacity(48 + target_info.len());
    t2.extend_from_slice(b"NTLMSSP\0");
    t2.extend_from_slice(&2i32.to_le_bytes());
    t2.extend_from_slice(&0i16.to_le_bytes());
    t2.extend_from_slice(&0i16.to_le_bytes());
    t2.extend_from_slice(&48i32.to_le_bytes());
    t2.extend_from_slice(&0x00088205i32.to_le_bytes());
    t2.extend_from_slice(&unhex("0123456789abcdef"));
    t2.extend_from_slice(&0i64.to_le_bytes());
    t2.extend_from_slice(&(target_info.len() as i16).to_le_bytes());
    t2.extend_from_slice(&(target_info.len() as i16).to_le_bytes());
    t2.extend_from_slice(&48i32.to_le_bytes());
    t2.extend_from_slice(&target_info);
    // Time zero is 1601 in the server's reckoning: the Unix time that maps to it.
    let t3 = PlatformAuth::type3(&t2, "User", "Password", Some("Domain"), Some("COMPUTER"), &unhex("aaaaaaaaaaaaaaaa"), -11644473600000).expect("type 3");
    let lm_off = i32_at(&t3, 16) as usize;
    let nt_off = i32_at(&t3, 24) as usize;
    let lm = PlatformAuth::hex(&t3[lm_off..lm_off + 24]);
    let proof = PlatformAuth::hex(&t3[nt_off..nt_off + 16]);
    assert!("86c35097ac9cec102554764a57cccc19aaaaaaaaaaaaaaaa" == lm, "LMv2 response {lm}");
    assert!("68cd0ab851e51c96aabc927bebef6a1c" == proof, "NTProofStr {proof}");
    assert!(i32_at(&t3, 8) == 3 && &t3[0..7] == b"NTLMSSP", "an authenticate message");
}

#[test]
fn the_digest_response_matches_rfc_2617() {
    let header = PlatformAuth::digest(
        Some(
            "realm=\"testrealm@host.com\", qop=\"auth,auth-int\", nonce=\"dcd98b7102dd2f0e8b11d0f600bfb0c093\", \
             opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"",
        ),
        "GET",
        "/dir/index.html",
        "Mufasa",
        "Circle Of Life",
        "0a4f113b",
        1,
        None,
    );
    assert!(header.contains("response=\"6629fae49393a05397450978507c4ef1\""), "{header}");
    assert!(header.contains("opaque=\"5ccc069c403ebaf9f0171e9517f40e41\"") && header.contains("qop=auth") && header.contains("nc=00000001"), "{header}");
}

#[test]
fn credentials_are_picked_by_host_and_the_scheme_by_what_the_server_offers() {
    let rows = "true\t*.corp.test\tNTLMv2\talice\tpw\tCORP\tPC1\nfalse\t*\tBasic\toff\tx\t\t\ntrue\tapi.test\t\tbob\tpw2\t\t\n";
    let offered = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert!(PlatformAuth::login_for(rows, "intranet.corp.test").is_some_and(|l| l.user == "alice"), "by host pattern");
    assert!(PlatformAuth::login_for(rows, "other.test").is_none(), "a disabled row is not used");
    assert!(PlatformAuth::choose("NTLMv2", &offered(&["negotiate", "ntlm", "basic"])) == Some("ntlm"), "the named scheme when offered");
    assert!(PlatformAuth::choose("", &offered(&["basic", "digest"])) == Some("digest"), "else the strongest offered");
    assert!(PlatformAuth::choose("NTLMv2", &offered(&["basic"])) == Some("basic"), "falling back to what there is");
    assert!(PlatformAuth::choose("Basic", &offered(&["negotiate"])).is_none(), "nothing usable");
}

#[test]
fn a_401_is_answered_with_basic_credentials_once() {
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    let s = Arc::clone(ctx.settings());
    let expected = format!("Basic {}", STANDARD.encode(b"bob:s3cret"));
    let hits = Arc::new(AtomicI32::new(0));
    let server = TcpListener::bind("127.0.0.1:0").expect("listen");
    let port = server.local_addr().expect("address").port();
    let counted = Arc::clone(&hits);
    thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut c, _)) = server.accept() else { continue };
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            let req: String = buf[..n].iter().map(|&b| char::from(b)).collect();
            counted.fetch_add(1, Ordering::SeqCst);
            let ok = req.contains(&format!("Authorization: {expected}"));
            let body = if ok { "welcome" } else { "denied" };
            let head = if ok { "HTTP/1.1 200 OK\r\n" } else { "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"x\"\r\n" };
            let _ = c.write_all(format!("{head}Connection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            let _ = c.flush();
        }
    });
    struct Finally(Arc<Settings>);
    impl Drop for Finally {
        fn drop(&mut self) {
            self.0.remove(PlatformAuth::ROWS);
            HttpClient::set_gate(None);
            PlatformAuth::bind(None);
            NetworkConfig::bind(None);
        }
    }
    let _finally = Finally(Arc::clone(&s));
    s.set(PlatformAuth::ROWS, "true\t127.0.0.1\tBasic\tbob\ts3cret\t\t\n");
    let req = HttpMessage::new(b"GET /private HTTP/1.1\r\nHost: x\r\n\r\n".to_vec());
    let r = HttpClient::new().send(&HttpService::new("127.0.0.1", i32::from(port), false), &req, &HttpClientOptions::new());
    assert!(
        r.ok() && r.response.as_ref().unwrap().status_code() == 200,
        "let in on the second send: {}",
        r.response.as_ref().filter(|_| r.ok()).map_or(r.error.clone(), |m| m.status_code().to_string())
    );
    let n = hits.load(Ordering::SeqCst);
    assert!(n == 2, "two sends, no more: {n}");
}
