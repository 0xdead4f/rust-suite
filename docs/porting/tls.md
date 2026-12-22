# Port notes: tls

Java files: src/opensuite/core/NetworkConfig.java: the TLS part. Covers startup flags (TLS_UNBLOCK, TLS_NO_SNI, TLS_RENEGOTIATION), context(host) with cache, TRUST_ALL, keyManagers (PKCS#12), trustManagers (system plus CA rows), prepare(SSLSocket), supported(), usable/has, the TLS part of probeHttp2 (ALPN h2 probe), and the TLS session-resume setting, src/opensuite/core/HttpClient.java: the SSLSocket part. Covers createSocket over the base socket, SNIHostName(host), prepare, startHandshake, the SSLException texts behind 'TLS error: ...', and the full-duplex socket read/write/close, src/opensuite/core/Http2Client.java: build(). Covers the per-host SSLContext vs the shared trust-all context, ALPN h2/http1.1 through the HTTP client library, and the connect timeout of max(1000, connectTimeoutMs)

## API

Module crates/rustsuite-core/src/core: network_config.rs, http_client.rs, http2_client.rs, all re-exported through the core glob.

NetworkConfig (unit struct; process-wide state)
- Kept: the TLS_* setting keys and HTTP2_DEFAULT; bind(Option<Arc<Settings>>), whose listener clears the context cache on any 'tls.' key; verifies(); special(host); client_row(rows, host) -> Option<Vec<String>>; usable(supported, chosen) -> Vec<String>; has(names, name); remember(&Settings, host, der); common_name(dn); certificate_names(der); describe_client_certificate(file, Option<&str>) -> Result<[String; 5], String>.
- apply_startup(&Settings): reads TLS_UNBLOCK (default true), TLS_NO_SNI and TLS_RENEGOTIATION into statics and clears the context cache. Call it once at launch, before any TLS connection.
- context(host) -> Result<Arc<TlsContext>, NetError>: same signature as before. Cached per (verify?, client row) as in Java.
- prepare(ssl: &mut openssl::ssl::SslRef, host): applies the protocol and cipher mode ('all' or 'custom') and, when verifying, the identity check.
- handshaken(ssl: &SslRef, host): records the peer certificate in TLS_SERVER rows.
- supported() -> [Vec<String>; 2]: [protocols newest first, suites in JSSE order and JSSE names].
- trust_all_context() -> Result<Arc<TlsContext>, NetError>: replaces trust_all_config, whose only caller was http2_client.

TlsContext (pub struct, opaque)
- Wraps an openssl SslContext and an optional per-'host:port' session cache.
- pub(crate) ssl(host, port: i32, sni: Option<&str>) -> Result<Ssl, ErrorStack> sets SNI unless TLS_NO_SNI and resumes the last session.

Crate-internal helpers
- network_config: sni_name(host) -> Option<String>, check_identity(&mut SslRef, host), tls_failure(&SslRef, ssl::Error, host, eof) -> NetError (JSSE wording), os_message.
- http_client: handshake(Ssl, &TcpStream, host) -> Result<SslStream<MemIo>, NetError>, and MemIo (an in-memory BIO, also under the proxy's server-side TlsSession).

HttpClient and ClientSocket
- HttpClient::open_socket(svc, connect_ms, read_ms) -> Result<Arc<ClientSocket>, NetError> is unchanged.
- ClientSocket keeps Read and Write for &ClientSocket and close(). TLS is now OpenSSL over a memory BIO with separate state, read and write locks, so one thread can write while another is blocked reading, and close() ends a blocked read.

Http2Client
- Http2Client::send(svc, req, opt) -> HttpClientResult is unchanged.
- It runs hyper-util's legacy Client over a private Connector (tower Service<Uri>): HttpConnector TCP, then tokio-openssl TLS with ALPN 'h2,http/1.1' (none for HttpMode::Http1), with negotiated_h2 reported to hyper.
- Runs on the static 2-worker tokio runtime 'http2-client'. Two shared clients (h2+http1, http1-only) are kept unless !opt.h2_reuse or NetworkConfig::special(host), which gets a per-host client.

Threading
- Every TLS entry point is blocking and Send+Sync.
- Statics: the CONTEXTS Mutex<HashMap>, the SUPPORTED LazyLock (probes OpenSSL once), and the SYSTEM_ROOTS LazyLock (reads the OS store once, on first verified context).

Errors
- HTTP/1 TLS failures read 'TLS error: <JSSE text>'. HTTP/2 errors are the innermost cause, as before.

## What the UI layer must do

Settings > Network > TLS page (Java's settings page for these keys):

Protocol and cipher mode
- A radio for TLS_PROTOCOLS: "all" or "custom".
- The custom protocol and cipher checklists must be filled from NetworkConfig::supported(), not a hard-coded JSSE list. The names are JSSE-style (TLSv1.3/TLSv1.2/TLSv1.1/TLSv1; TLS_* and SSL_* suites) but are what this OpenSSL build really speaks, so there is no SSLv3.
- Store the choices comma-separated in TLS_CUSTOM_PROTOCOLS and TLS_CUSTOM_CIPHERS.

Rows
- Client-certificate rows (TLS_CLIENT): when the user picks a PKCS#12 file and password, call NetworkConfig::describe_client_certificate(file, Some(pw)) to get [alias, subject CN, issuer CN, intermediate CN, key algorithm]. Show its Err string on failure.
- Client row layout: enabled\thost\tPKCS12\talias\tsubject\tissuer\tintermediate\tkey\tfile\tpassword.
- CA rows (TLS_CA): name\tfile, where the file is a PEM bundle or a single DER certificate.
- The seen-server-certificate table reads TLS_SERVER rows (host\tCN\tissuer CN\tbase64 DER), which NetworkConfig::remember writes after each handshake (newest 500).

Restart-only checkboxes
- TLS_UNBLOCK (default true), TLS_NO_SNI and TLS_RENEGOTIATION are "requires restart".
- The app must call NetworkConfig::apply_startup(&settings) once at launch before any TLS connection (ui/main.rs already does), then NetworkConfig::bind(Some(settings)).
- Other tls.* edits take effect on the next connection automatically through the bind listener. The UI does not need to clear anything.

Errors
- TLS errors reach the UI as HttpClientResult.error ("TLS error: ..." on HTTP/1).
- No GPUI was added to core.

## Deviations from the Java

- TLS backend: OpenSSL 3.6.3, vendored, replaces JSSE. The vendored build has no SSLv3, so SSLv3 is never listed or offered, even when unblocked. Java with TLS_UNBLOCK could speak SSLv3.
- TLS_UNBLOCK (default true) maps to OpenSSL security level 0 with TLS 1.0 as the floor; blocked maps to security level 1. In OpenSSL 3, level 1 refuses SSLv3, TLS 1.0 and 1.1, NULL and anonymous suites, MD5 and keys under 80 bits. This approximates jdk.tls.disabledAlgorithms rather than reproducing it; for example, the exact 3DES, DH-size and curve rules differ.
- TLS_RENEGOTIATION maps to SSL_OP_ALLOW_UNSAFE_LEGACY_RENEGOTIATION. SSL_OP_LEGACY_SERVER_CONNECT is always set, standing in for the JDK's default allowLegacyHelloMessages=true.
- Protocol selection: OpenSSL takes only a contiguous min..max version range. A custom set with a gap, such as TLSv1 plus TLSv1.2, also enables the versions in between. As in the JSSE, a protocol no enabled suite can run on is not offered. When nothing can be offered, min>max is set so the handshake fails with the JSSE text 'No appropriate protocol (protocol is disabled or cipher suites are inappropriate)'.
- TLS 1.2-and-below suites go through set_cipher_list and TLS 1.3 suites through set_ciphersuites, using OpenSSL names mapped from the IANA/JSSE names. The wire order is OpenSSL's preference order, not the order the user chose.
- supported(): protocols are the ones the library really produces a ClientHello for, newest first (TLSv1.3, TLSv1.2, TLSv1.1, TLSv1). Suites are read from a captured all-suites ClientHello, given IANA names, with the SSL_ prefix for IDs up to 0x001D as Java does, and sorted by JDK 17's JSSE preference order. Suites OpenSSL has but the JSSE lacks (ARIA, CAMELLIA, PSK, ...) follow in OpenSSL's order.
- The startup flags (TLS_UNBLOCK, TLS_NO_SNI, TLS_RENEGOTIATION) are process statics. apply_startup can set them either way and clears the context cache. Java's Security.setProperty and System.setProperty route was effectively one-way per process. The tests rely on switching them.
- Trust when verifying: the OS trust store (through rustls-native-certs) plus the CA rows replaces the JDK's cacerts. X509_V_FLAG_PARTIAL_CHAIN is set, so any trusted certificate, including a leaf in a CA row, is an anchor, as with PKIX TrustAnchors.
- Error texts: the JSSE wording is reproduced, less the Java exception class names it carried, for:
  - 'Received fatal alert: <jsse alert name>'
  - 'PKIX path building failed: unable to find valid certification path to requested target'
  - 'PKIX path validation failed: validity check failed', for a certificate expired or not yet valid
  - 'No subject alternative DNS name matching X found.' and 'No name matching X found'
  - 'No subject alternative names matching IP address X found' and 'No subject alternative names present'
  - 'Unsupported or unrecognized SSL message'
  - 'No appropriate protocol ...'
  - 'Remote host terminated the handshake'
  - 'Received close_notify during handshake'
  Any other SSL error carries OpenSSL's own reason text.
- Client certificate: OpenSSL sends the host's PKCS#12 key and chain whenever the server asks, even when the server's certificate_authorities list does not name its issuer. SunX509 would send nothing in that case. Only the first key entry is used, as before.
- SNI: follows Java's explicit `new SNIHostName(host)`. LDH labels of up to 63 bytes, no trailing dot. IPv4 literals do get SNI on the HTTP/1 path and the probe; IPv6 literals and non-ASCII names (no punycode) get none. The HTTP/2 path sends no SNI for IP literals, as the JDK client does.
- The shared HTTP/2 client (h2_reuse, non-special host) trusts every certificate and checks no host name. Java's shared client used a plain X509TrustManager, which the JSSE wraps in AbstractTrustManagerWrapper, and with the JDK HttpClient's HTTPS endpoint identification it still checked the name and the chain's algorithm constraints. Per-host contexts match Java: name checked only when verifying, since TRUST_ALL is an X509ExtendedTrustManager.
- The HTTP/2 connector sends no ALPN at all for HttpMode::Http1 (one client per ALPN set). The JDK chose the version per request on one client.
- The shared trust-all HTTP/2 context always resumes sessions; Java's shared SSLContext also kept its default session cache. Per-host contexts follow TLS_NO_RESUME: no session cache and SSL_OP_NO_TICKET.
- Sessions are cached per lowercased 'host:port' in each TlsContext through an ex_data key and the new-session callback, like JSSE's per-SSLContext client session cache. The cache dies with the context, which is dropped on any tls.* settings change.

## Open issues

- Shared HTTP/2 client name check (Http2Client::send with h2_reuse to a non-special host). Java's shared client still checked host names and certificate algorithm constraints, through JSSE's AbstractTrustManagerWrapper and JDK HttpClient endpoint identification. The port's shared client checks neither. For strict 1:1, give the shared slot in http2_client::client() VERIFY_PEER with a callback that accepts every error except X509_V_ERR_HOSTNAME_MISMATCH (62) and X509_V_ERR_IP_ADDRESS_MISMATCH (64), plus check_identity. Left as a documented deviation.
- No Java TLS integration test exists to port: Java's NetworkConfigTest and HttpClientOptionsTest are already ported and green. tests/tls_client_test.rs is new coverage the task asked for.
- Build requirement: the vendored OpenSSL (openssl-src) compiles from C source. CI and dev machines need a C compiler, perl and make, and the first build takes about 1-2 minutes longer.

## Tests

- a_tls_1_2_server_is_reached_without_verification <- new (the task asked for it; no Java counterpart)
- tls_1_0_is_spoken_once_the_blocked_algorithms_are_unblocked <- new (task: TLS 1.0 handshakes when TLS_UNBLOCK is on)
- tls_1_0_is_refused_while_the_algorithms_stay_blocked <- new (task: TLS 1.0 is refused when it is off; expects 'TLS error: Received fatal alert: protocol_version')
- a_pkcs12_client_certificate_is_shown_to_a_server_that_asks_for_one <- new (task: PKCS#12 client certificate; also checks describe_client_certificate)
- http2_is_spoken_when_the_server_chooses_it_over_alpn <- new (task: HTTP/2 over ALPN, end to end through hyper and tokio-openssl)
- verification_trusts_the_custom_authorities_and_checks_the_name <- new (PKIX text, CA row trusted, IP SAN mismatch text)
- custom_protocols_and_ciphers_are_the_ones_offered <- new (custom TLSv1.2 plus CBC suite; TLS 1.3 is not offered when no 1.3 suite is chosen)
- a_server_that_hangs_up_or_does_not_speak_tls_is_reported_in_the_jsse_words <- new ('Remote host terminated the handshake', 'Unsupported or unrecognized SSL message')
- what_the_library_speaks_is_listed_newest_first_in_the_jsse_order <- new (supported() order, names and SSL_ prefix; no SCSV)
- core::http_client::tests::a_tls_exchange_runs_over_the_suites_own_socket_and_the_http2_path_falls_back_to_http1 <- existing Rust-only unit test, now run against an OpenSSL SslAcceptor instead of a rustls server
- core::http_client::tests::a_tls_socket_writes_while_a_read_waits_and_closing_it_ends_the_read <- existing Rust-only unit test, now run against an OpenSSL SslAcceptor
- network_config_test::verification_is_off_unless_asked_for_and_then_uses_a_checking_context <- NetworkConfigTest 'verification is off unless asked for, and then uses a checking context' (unchanged, still green on the OpenSSL TlsContext)
- network_config_test::custom_protocols_and_ciphers_are_the_chosen_ones_that_the_runtime_supports <- NetworkConfigTest 'custom protocols and ciphers are the chosen ones that the runtime supports' (unchanged, green)

## Shared changes

- crates/rustsuite-core/Cargo.toml [dependencies], via `cargo add -p rustsuite-core openssl --features vendored`: openssl = { version = "0.10.82", features = ["vendored"] }. This builds OpenSSL 3.6.3 from source through openssl-src, which needs a C compiler, perl and make at build time.
- crates/rustsuite-core/Cargo.toml, via `cargo add -p rustsuite-core tokio-openssl`: tokio-openssl = "0.6.5", for the HTTP/2 TLS connector.
- crates/rustsuite-core/Cargo.toml, via `cargo add -p rustsuite-core tower-service@0.3`: tower-service = "0.3", the Service<Uri> trait that hyper-util's legacy Client needs from a custom connector. It was already in the lock tree.
- crates/rustsuite-core/Cargo.toml, via `cargo add -p rustsuite-core rustls-native-certs@0.8`: rustls-native-certs = "0.8", only to read the OS trust store as DER for OpenSSL when verification is on.
- rustls, hyper-rustls and webpki-roots were later removed: the browser installer downloads through http2_client::download_client (NetworkConfig::verifying_context, the OS trust store).
- Cargo.lock: updated by cargo add (openssl, openssl-sys, openssl-src 300.6.1+3.6.3, openssl-macros, tokio-openssl, rustls-native-certs).
- No change to mod.rs, lib.rs, API.md or PORTING.md. TlsContext was already re-exported by the core module's glob.
