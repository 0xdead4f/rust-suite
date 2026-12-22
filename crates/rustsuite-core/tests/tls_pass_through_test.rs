//! Which destinations a pass-through entry covers, and that a covered tunnel is relayed byte for byte.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use parking_lot::Mutex;
use rustsuite_core::core::{Settings, SuiteContext};
use rustsuite_core::proxy::{ProxyServer, TlsPassThrough};

/// The list lives in the process-wide test store: the cases that write it take turns.
static LIST: Mutex<()> = Mutex::new(());

#[test]
fn an_entry_covers_its_host_on_every_port_or_one_port_when_given() {
    assert!(TlsPassThrough::matches_entry("api.example.com", "API.example.com", 443), "host, any case");
    assert!(TlsPassThrough::matches_entry("api.example.com", "api.example.com", 8443), "no port covers every port");
    assert!(TlsPassThrough::matches_entry("api.example.com:8443", "api.example.com", 8443), "matching port");
    assert!(!TlsPassThrough::matches_entry("api.example.com:8443", "api.example.com", 443), "other port");
    assert!(!TlsPassThrough::matches_entry("api.example.com", "xapi.example.com", 443), "no partial match");
    assert!(!TlsPassThrough::matches_entry("", "api.example.com", 443), "an empty entry covers nothing");
}

#[test]
fn wildcards_cover_subdomains_and_star_dot_covers_the_bare_domain_too() {
    assert!(TlsPassThrough::matches_entry("*.example.com", "a.b.example.com", 443), "nested subdomain");
    assert!(TlsPassThrough::matches_entry("*.example.com", "example.com", 443), "bare domain");
    assert!(!TlsPassThrough::matches_entry("*.example.com", "badexample.com", 443), "different domain");
    assert!(TlsPassThrough::matches_entry("cdn*.example.*", "cdn42.example.net", 443), "wildcards anywhere");
    assert!(TlsPassThrough::matches_entry("*", "anything.test", 1), "a lone star covers everything");
}

#[test]
fn the_list_is_stored_in_settings_tidied_and_free_of_duplicates() {
    let _list = LIST.lock();
    let s = Settings::in_memory();
    s.remove(TlsPassThrough::LIST_KEY);
    assert!(TlsPassThrough::entries(&s).is_empty(), "empty by default");
    assert!(TlsPassThrough::add(&s, " https://Pinned.example.com:8443/path "), "added");
    assert!(!TlsPassThrough::add(&s, "pinned.example.com:8443"), "duplicate ignored");
    assert!(!TlsPassThrough::add(&s, "   "), "blank ignored");
    assert_eq!(TlsPassThrough::entries(&s), ["Pinned.example.com:8443"], "URL reduced to host and port");
    assert!(TlsPassThrough::matches(&TlsPassThrough::entries(&s), "pinned.example.com", 8443), "list match");
    assert!(!TlsPassThrough::matches(&TlsPassThrough::entries(&s), "other.example.com", 8443), "list miss");
    s.remove(TlsPassThrough::LIST_KEY);
}

#[test]
fn a_passed_through_tunnel_is_relayed_untouched_and_kept_out_of_the_history() {
    let _list = LIST.lock();
    let ca_dir = std::env::temp_dir().join(format!("rustsuite-pt-ca-{}", std::process::id()));
    std::fs::create_dir_all(&ca_dir).unwrap();
    let relayed = relay(&ca_dir);
    let _ = std::fs::remove_dir_all(&ca_dir);
    let (reply, sent, got, recorded) = relayed.unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "tunnel established");
    assert_eq!(got, sent, "bytes relayed both ways unchanged");
    assert_eq!(recorded, 0, "nothing recorded in the history");
}

fn relay(ca_dir: &Path) -> io::Result<(String, Vec<u8>, Vec<u8>, usize)> {
    // Echoes whatever arrives, so the client gets its own bytes back only if nothing terminated the tunnel.
    let echo = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let echo_port = echo.local_addr()?.port();
    std::thread::spawn(move || {
        if let Ok((mut c, _)) = echo.accept() {
            let mut buf = [0u8; 1024];
            while let Ok(n) = c.read(&mut buf) {
                if n == 0 || c.write_all(&buf[..n]).and_then(|_| c.flush()).is_err() {
                    break;
                }
            }
        }
    });

    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port();
    let _ = Settings::in_memory();
    let ctx = SuiteContext::new();
    TlsPassThrough::add(ctx.settings(), &format!("127.0.0.1:{echo_port}"));
    let server = ProxyServer::new(&ctx, ca_dir).map_err(io::Error::other)?;
    server.listeners()[0].port = i32::from(port);
    server.start_all();
    let exchanged = (|| -> io::Result<(String, Vec<u8>, Vec<u8>)> {
        let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        c.set_read_timeout(Some(Duration::from_millis(5000)))?;
        let target = format!("127.0.0.1:{echo_port}");
        c.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes())?;
        c.flush()?;
        let reply = read_until_blank_line(&mut c)?;
        // No TLS ClientHello: an intercepting proxy would fail the handshake here.
        let sent = b"\x01\x02not-tls\r\n\r\nraw bytes".to_vec();
        c.write_all(&sent)?;
        c.flush()?;
        let mut got = vec![0u8; sent.len()];
        c.read_exact(&mut got)?;
        Ok((reply, sent, got))
    })();
    server.stop_all();
    ctx.settings().remove(TlsPassThrough::LIST_KEY);
    let (reply, sent, got) = exchanged?;
    Ok((reply, sent, got, ctx.store().size()))
}

fn read_until_blank_line(input: &mut impl Read) -> io::Result<String> {
    let mut sb = String::new();
    let mut b = [0u8; 1];
    while input.read(&mut b)? == 1 {
        sb.push(char::from(b[0]));
        if sb.ends_with("\r\n\r\n") {
            break;
        }
    }
    Ok(sb)
}
