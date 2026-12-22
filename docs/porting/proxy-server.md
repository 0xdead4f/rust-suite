# Port notes: proxy-server

Java files: src/opensuite/proxy/ProxyServer.java (with inner Connection, Observer, Staged), src/opensuite/proxy/ProxyListener.java (with Bind, Cert), src/opensuite/proxy/CertificateAuthority.java (with Pair), src/opensuite/proxy/CertificateActions.java (non-Swing: texts, page checks, export/import/regenerate, file formats), src/opensuite/proxy/WebSocketConnection.java, src/opensuite/proxy/HistoryModel.java (non-Swing table logic), src/opensuite/proxy/ProxyTool.java (non-Swing: init/shutdown/state, out-of-scope logic, intercept toggle, proxy.opt.* option table and application, interceptAtStartup)

## API

Module rustsuite_core::proxy:
- ProxyListener {running, port:i32, bind: ProxyListenerBind{Loopback(default),All,Specific}, bind_address, invisible, redirect_host, redirect_port:i32, force_tls, cert: ProxyListenerCert{SelfSigned,PerHost(default),SpecificHostname,Custom}, cert_hostname, cert_file, cert_password, tls_protocols, http2}. Serde with #[serde(default)], Clone. DEFAULT_PORT=8080; new(port); Default=new(8080); bind_host(); interface_label(); redirect_label(); cert_label(); tls_label(); copy().
- CertificateAuthority::new(dir:&Path)->anyhow::Result<Self> (~/.rustsuite/ca/ca.p12, alias 'ca', password 'rustsuite', reads old 'opentrap'; an unreadable store is renamed ca.p12.unreadable-<ms>). Methods: set_aside()->Option<&Path>; set_legacy_protocols(bool); read_files(&Path,&Path) and read_store(&Path,&str) -> Result<CertificateAuthorityPair{pub cert:X509, pub key:PKey<Private>}>; adopt(pair); ca_key_der(); store_bytes(pw) (alias 'cacert'); ca_certificate_der(); spki_fingerprint() (base64 SHA-256 of the SPKI, 44 chars); store_path(); context_for(host, Option<&ProxyListener>)->anyhow::Result<Arc<openssl::ssl::SslContext>> (cached, at most 512 entries); cache_key(host,cfg).
- ProxyServer::new(&Arc<SuiteContext>, ca_dir)->anyhow::Result<Arc<ProxyServer>>. Pub fields: options: RwLock<ProxyOptions> (all Java switches with Java defaults: intercept_requests, intercept_responses, intercepting_enabled, fix_request_newlines, update_content_length_*, unpack_gzip, http10, log_out_of_scope, strip_proxy_headers, http10_responses, close_responses, close_requests, remove_unsupported_encodings, strip_ws_extensions, unpack_requests, disable_web_interface, suppress_errors, dont_log, highlight_unhidden, https_links_to_http, remove_secure_flag, match_replace_in_scope_only, ws_match_replace_in_scope_only, unhide_hidden_fields, enable_disabled_fields, remove_length_limits, remove_js_validation, remove_all_java_script, remove_object_tags, strip_security_headers); request_rules / response_rules: RwLock<Vec<ProxyRule>>; match_replace: RwLock<Vec<MatchReplaceRule>>; ws_match_replace: Arc<RwLock<Vec<MatchReplaceRule>>>. Methods: default_port(); ca(); intercept_queue(); listeners()->MutexGuard<Vec<ProxyListener>> (do not hold it across start_all/stop_all); set_observer(Option<Arc<dyn ProxyServerObserver{exchange_logged(&Arc<LogEntry>)}>>); settings(); stage_show(Option<&str>, Vec<u8>)->String ('http://rustsuite/show/<32 hex>'); start_all(); start(&mut ProxyListener)->bool; stop(&mut ProxyListener); stop_all() (also releases held intercepts); any_running(); on_listeners_changed(Arc<dyn Fn()+Send+Sync>); summary(&[ProxyListener]); apply_response_modification(&mut HttpMessage). Statics: supported_encodings, tidy_trailing_newlines, unpack_request_body, strip_proxy_headers, wanted_protocols, apply_protocols(&mut SslRef, Option<&ProxyListener>)->Option<(SslVersion,SslVersion)>; const SUPPORTED_PROTOCOLS. Implements BrowserProxy (for EmbeddedBrowser::launch). Threads: 'proxy-accept-<port>' per listener; 'proxy-conn' per connection (at most 400, then on the accept thread); 'proxy-passthrough'; 'ws-s2c-<id>'. Exchanges are logged to ctx.store() and site_map_changed; WebSocket frames go to ctx.ws_store().
- WebSocketConnection: global switches as fns intercepting/set_intercepting, intercept_client_to_server/set_..., intercept_server_to_client/set_..., intercept_in_scope_only/set_..., set_in_scope(Option<InScopeTest = Arc<dyn Fn(&str)->bool>>), holds(c2s, host), live()->Vec<Arc<Self>>, set_interceptor(Option<Arc<dyn WsInterceptor>>), add_live_listener(Arc<dyn Fn()>). Instance: pub id:i32, pub service:Option<HttpService>; new(ctx, service, client_out, server_out, rules:Option<Arc<RwLock<Vec<MatchReplaceRule>>>>)->Arc; run(&Arc<Self>, &mut dyn Read, Box<dyn Read+Send>) (blocks); send_text_to_server(&str)->io::Result<()>; Display '#id host'.
- CertificateActions (consts TITLE, LABELS[5], INTRO, EXPORT_HEADING, IMPORT_HEADING, FIRST_PAGE_BUTTONS, PAGE_BUTTONS, STORE_PASSWORD_LABEL, SELECT_FILE, CERTIFICATE_FILE_PROMPT, KEY_FILE_PROMPT, STORE_FILE_PROMPT, PASSWORD_LABEL, PASSWORD_REQUIRED, BOTH_FILES_REQUIRED, FILE_REQUIRED, REGENERATE_TITLE, REGENERATE_CONFIRM). Fns: export_bytes(ca, CertificateChoice, pw); export(ctx, path, what, data)->Result<String>; check_store_password / check_files / check_store -> Option<&str>; import_files / import_store -> Result<String>; failure(choice,&anyhow::Error); regenerate(ctx, server)->Result<String,String>. CertificateChoice {ExportCertificateDer, ExportKeyDer, ExportStore, ImportFiles, ImportStore} with ALL, is_export(), export_file()->Option<(file name, what)>.
- HistoryModel::new(Option<&str> tool) with HISTORY_COLUMNS[18], HistoryCell{Null,Int,Long,Bool,Str}, HistoryChange{RowsInserted,DataChanged}, HistoryPredicate, HistoryListener. Methods: add, reapply, reload, clear, at(i32), remove, set_filter(Option<HistoryPredicate>), row_count, value_at(row,col), add_listener.
- ProxyTool::new()->Arc<ProxyTool> implements core ToolModule: name 'proxy'; init makes and starts the server, wires log-out-of-scope and the scope listener, and publishes the proxy port, CA SPKI and browser binary; shutdown calls stop_all; save/restore_state carry the HistoryFilter as JSON. Also: server(), always_tabbed(), consts INTERCEPT_STARTUP, INTERCEPT_LAST, OPTION_PREFIX ('proxy.opt.'), OPTIONS[29]{key,default,label}, OUT_OF_SCOPE_TITLE/QUESTION/ALWAYS/BUTTONS; intercept_at_startup(&Settings); ca_dir(); retry_server(&ctx)->Result<Arc<ProxyServer>,String>; set_out_of_scope_prompt(hook); should_ask_out_of_scope(); answer_out_of_scope(stop, always); intercept_label(on); set_intercepting(&ProxyServer, on) (an associated fn: the Intercept tab has the server, not the tool); strip_security_alert(on); option_value(&Settings,key); apply_option(&ProxyServer,key,on); bind_options() (idempotent); history_filter()->MutexGuard<HistoryFilter>; set_filter_restored(hook).

## What the UI layer must do

- Register ProxyTool::new() as a tool. After init, build its tabs: Intercept, HTTP history, WebSockets history, Match and replace, and a 'Proxy settings' launcher. If tool.server() is None, call retry_server(&ctx); on Err show the returned text as a note in both the proxy tab and the 'Proxy' settings page. Call tool.bind_options() once while building the tabs; it applies every proxy.opt.* setting now and on later changes, and installs the WebSocket in-scope predicate.
- Intercept tab: the toggle text is ProxyTool::intercept_label(on). Switch it on at start when ProxyTool::intercept_at_startup(settings) is true. A toggle change calls ProxyTool::set_intercepting(&server, on); show the idle state when off. Forward and Drop resolve the current InterceptPending (InterceptQueue::set_presenter shows held messages; the message editor edits them). Banners: the no-listeners banner shows ProxyServer::summary(&server.listeners()) and any_running() and refreshes through server.on_listeners_changed; the out-of-scope banner reads ProjectOptions.
- HTTP history: HistoryModel::new(Some("proxy")), fed from a ctx.store() listener (added, updated, reloaded). Apply the filter with set_filter(Some(Arc::new(move |e| filter.test(e)))) using tool.history_filter(). 'Filter on' switched off calls set_filter(None). A scope listener sets filter.scope and reapplies. Register set_filter_restored to reapply after a project load. Render value_at (column 16 is a Long, sorted numerically).
- Options page: render ProxyTool::OPTIONS with their labels, bound to settings keys 'proxy.opt.<key>', grouped as Java does:
  - Request interception: interceptRequests, fixNewlines, clRequests.
  - Response interception: interceptResponses, clResponses.
  - WebSocket interception: wsClientToServer, wsServerToClient, wsInScopeOnly.
  - Response modification: unhide, then highlightUnhidden indented and enabled only while unhide is on, then enableDisabled, removeLimits, removeJsValidation, removeAllJs, removeObjects, httpsToHttp, removeSecure and stripSecurityHeaders. A user click on stripSecurityHeaders raises ctx.alert("proxy", ProxyTool::strip_security_alert(on)); show the note text below.
  - Miscellaneous: http10 through dontLog, plus the settings-only 'http.unpackGzip' box and the "Don't send items ... if out of scope" box bound to !LOG_OUT_OF_SCOPE.
  - Radios: ProjectOptions::OUT_OF_SCOPE_CHOICE (stop/ask/keep, default ask) and ProxyTool::INTERCEPT_STARTUP (always/never/restore, default never).
  - Tables: listeners (labels from ProxyListener, the dialog edits copy(), start and stop through server.start/stop); request_rules and response_rules; match_replace and ws_match_replace, whose 'Only apply to in-scope items' boxes set options.match_replace_in_scope_only and options.ws_match_replace_in_scope_only; TLS pass-through through TlsPassThrough.
- Out-of-scope prompt: register set_out_of_scope_prompt. The hook runs on the scope-listener thread, so forward it to the UI thread. If should_ask_out_of_scope() still holds, show OUT_OF_SCOPE_TITLE, OUT_OF_SCOPE_QUESTION, the OUT_OF_SCOPE_ALWAYS checkbox and Yes/No. Closing the dialog does nothing; otherwise call answer_out_of_scope(yes, ticked).
- CA certificate dialogs: the first page shows the LABELS radios under the Export and Import headings, with Next/Cancel. Exports use a file chooser with the name from CertificateChoice::export_file(); the keystore export first asks for a password (check_store_password). Import pages use check_files or check_store, with 'Select file ...' buttons. Show the Ok message as info and failure(choice, e) as a warning; Back returns to the first page. Regenerate: an OK/Cancel warning with REGENERATE_CONFIRM and REGENERATE_TITLE, then CertificateActions::regenerate, showing Ok as info and Err as a warning.
- Threading: ProxyServerObserver callbacks, on_listeners_changed hooks, HistoryModel events (on the caller's thread) and WebSocketConnection live listeners all fire off the UI thread. Forward them.
- The WebSockets tool uses WebSocketConnection::set_interceptor and set_intercepting for its intercept box, live() for the connection list, and send_text_to_server for replay.
- 'Open browser' calls EmbeddedBrowser::launch(&*server, ...), since ProxyServer implements BrowserProxy. 'Show in browser' uses server.stage_show(url, bytes) and opens the returned URL.

## Deviations from the Java

- Certificates are minted with OpenSSL's X509Builder, not rcgen as suggested, so they match Bouncy Castle exactly: same extensions and criticality, UTF8String DN (CN, O, OU order), serial now(+host.hashCode()), validity now-24h to +824d (leaf: Apple's verifier refuses more than 825 days in all) or +3650d (CA), SHA256withRSA, SKI on the CA, and SAN written as hand-encoded DER. The CA DER is 876 bytes, the same as BC's. rcgen was not made an optional dependency
- BC's X500Name string parsing of 'CN=<host minus commas>, O=RustSuite' is not reproduced for DN special characters (+ = " \): the host is put into CN verbatim, commas removed
- SAN iPAddress uses Rust's IpAddr parser, so dotted quads with leading zeros (e.g. 010.0.0.1) are refused with 'IP Address is invalid'. BC accepted them
- TLS protocols: OpenSSL takes a min..max range, so a non-contiguous list (e.g. 'TLSv1, TLSv1.3') enables everything between. SSLv3 and SSLv2Hello are not supported by this OpenSSL and are dropped as unknown names. CertificateModeTest's protocol case checks wanted_protocols/apply_protocols' return value instead of SSLSocket.getEnabledProtocols
- TLS_UNBLOCK (tls.java.unblockAlgorithms, default true) was a JVM-wide security property. Here it is read once when ProxyServer is made and applied to the CA's contexts: on = any version with cipher list 'DEFAULT:@SECLEVEL=0', off = TLS 1.2 minimum
- Bind ALL binds IPv4 0.0.0.0 only (Java's wildcard ServerSocket was dual-stack). The listen backlog is std's default instead of 100. The free-port probe binds and drops the same way
- A port outside 0..65535 counts as a failed start (alert plus false). Java threw IllegalArgumentException out of start()
- Stopping a listener: the accept thread owns the socket, so stop wakes it with a self-connection and waits up to 2 s for the port to be released.
- Pool: no idle thread reuse. Each connection gets a new 'proxy-conn' thread, at most 400 at once; beyond that a new connection waits up to a second for one to end and is then closed, with an alert (Java ran it on the accept thread, which connections that wait for one another could hold for good). The 'failed to allocate memory - consider saving your work' alert fires when a thread cannot be spawned (Rust has no OutOfMemoryError)
- on_listeners_changed hooks, the ProxyServerObserver callbacks and WebSocketConnection live listeners run synchronously on the proxy thread (Java used invokeLater on the EDT for listener hooks)
- ProxyServer's public volatile switches are grouped in `ProxyOptions` behind `server.options: RwLock`. The rule lists are RwLock<Vec<..>>; ws_match_replace is Arc<RwLock<Vec<..>>> shared with live relays
- The rustsuite.port system property is the RUSTSUITE_PORT environment variable
- CertificateAuthority messages: an unreadable key file reports its path (as Java's NoSuchFileException message did). A PEM key whose base64 cannot be decoded gets the PKCS#8 message. PKCS#12 entries are taken in file order. Custom-listener store errors other than a wrong password or missing file carry OpenSSL/p12-keystore text instead of JDK text
- Owner-only files on Windows use `icacls <file> /inheritance:r /grant:r %USERNAME%:F` (Java used AclFileAttributeView). The isolation test asserts permissions on Unix only
- WebSocketConnection: Java's public static volatile fields are getter/setter functions, and service is Option<HttpService>. A panic in the client-to-server pump is re-raised after cleanup, so it reaches the connection's 'proxy connection handling failed for /addr' handler; there is no 'WebSocket relay error: ...' alert, a failed handshake is answered with a 502 and recorded with its error. Text frames are decoded with from_utf8_lossy
- HistoryModel: change events fire after the rows are updated, outside the lock (Java fired inside synchronized). value_at past the last row returns HistoryCell::Null (Java threw IndexOutOfBoundsException). Time is formatted with chrono Local '%H:%M:%S %-d %b %Y'
- CertificateActions is split: the UI owns the dialogs. The Rust side returns the info message, or a warning via failure(). regenerate treats a missing store as success (Files.deleteIfExists)
- ProxyTool: save_state always returns the history filter (Java returned null when the history tab had never been built). The proxy.opt.* options are applied by bind_options(), which the UI calls when it builds the tabs (Java applied them while building the options page). The out-of-scope question and 'filter restored' are hooks the UI sets. retry_server takes the context explicitly
- Exception texts: `{e}` prints the anyhow top-level message (Java getMessage). 'could not publish proxy routing info: ' is followed by the message without a Java exception class name
- TlsSession.close sends close_notify only when no writer holds the session at that moment (the same rule core ClientSocket uses)

## Open issues

- UI layer still to build (not in this scope): Swing views of ProxyTool.java (InterceptPanel, HistoryPanel, OptionsPanel, NoListenersBanner, OutOfScopeBanner) and of ListenersPanel/ListenerDialog, InterceptRulesPanel, MatchReplacePanel, TlsPassThroughPanel, BrowserSettingsPanel, plus the CertificateActions dialogs. The logic and texts they need are exposed as listed in ui_notes
- No Java test case in the proxy-server scope is left unported (ProxyDefaultsTest 11, ProxyOptionsTest 13, CertificateAuthorityIsolationTest 7, CertificateModeTest 6, TlsPassThroughTest relay case 1)

## Tests

- proxy_defaults_test::a_new_listener_is_on_port_8080_and_set_to_run <- ProxyDefaultsTest 'a new listener is on port 8080 and set to run'
- proxy_defaults_test::the_startup_listener_uses_8080_when_no_port_is_configured <- 'the startup listener uses 8080 when no port is configured'
- proxy_defaults_test::the_rustsuite_port_property_overrides_the_default <- 'the rustsuite.port property overrides the default'
- proxy_defaults_test::an_invalid_rustsuite_port_falls_back_to_8080 <- 'an invalid rustsuite.port falls back to 8080'
- proxy_defaults_test::the_status_line_names_the_address_and_port_that_is_listening <- same
- proxy_defaults_test::the_status_line_lists_every_running_listener_and_skips_stopped_ones <- same
- proxy_defaults_test::a_listener_names_the_address_it_is_bound_to <- same
- proxy_defaults_test::an_edit_is_only_kept_when_the_dialog_is_accepted <- same
- proxy_defaults_test::the_machine_offers_at_least_loopback_to_bind_to <- same
- proxy_defaults_test::tidying_new_lines_leaves_one_blank_line_before_the_body <- same
- proxy_defaults_test::the_status_line_says_plainly_when_nothing_is_listening <- same
- proxy_options_test::a_listener_whose_port_is_taken_at_start_moves_to_the_next_free_port <- ProxyOptionsTest same name
- proxy_options_test::a_listener_whose_port_is_free_at_start_keeps_it <- same
- proxy_options_test::a_kept_alive_proxy_connection_goes_on_as_connection_keep_alive <- same
- proxy_options_test::encodings_the_suite_cannot_unpack_are_taken_out_of_accept_encoding <- same
- proxy_options_test::a_gzip_request_body_is_unpacked_and_its_headers_put_right <- same
- proxy_options_test::a_body_that_is_not_what_it_claims_is_left_alone <- same
- proxy_options_test::the_secure_flag_comes_off_every_cookie_and_nothing_else_changes <- same
- proxy_options_test::https_links_become_http_links <- 'HTTPS links become HTTP links'
- proxy_options_test::unhidden_fields_are_marked_only_when_highlighting_is_on <- same
- proxy_options_test::the_default_rules_are_the_references_in_its_order <- same
- proxy_options_test::interception_at_startup_follows_the_setting <- same
- proxy_options_test::web_socket_messages_are_held_by_direction_and_by_scope <- same
- proxy_options_test::a_listener_whose_port_is_taken_reports_that_it_did_not_start_and_starts_once_moved <- same
- certificate_authority_isolation_test::two_installations_never_share_a_private_key <- CertificateAuthorityIsolationTest same
- certificate_authority_isolation_test::an_existing_authority_is_reused_not_replaced <- same
- certificate_authority_isolation_test::the_key_is_readable_only_by_its_owner <- same (assertion on unix)
- certificate_authority_isolation_test::a_store_made_before_the_product_was_renamed_still_opens_and_keeps_its_authority <- same
- certificate_authority_isolation_test::a_store_that_cannot_be_read_is_set_aside_and_the_proxy_still_gets_an_authority <- same
- certificate_authority_isolation_test::a_certificate_and_key_exported_from_one_installation_are_imported_into_another <- same
- certificate_authority_isolation_test::a_wrong_file_is_refused_and_the_authority_in_use_stays <- same
- certificate_mode_test::the_cache_is_keyed_by_what_will_be_presented_not_the_host_alone <- CertificateModeTest same
- certificate_mode_test::a_per_host_listener_presents_a_certificate_the_ca_signed <- same (also verifies the leaf's signature and issuer)
- certificate_mode_test::a_self_signed_listener_still_serves_without_the_ca <- same
- certificate_mode_test::a_named_listener_serves_the_same_certificate_for_every_host <- same (Arc::ptr_eq)
- certificate_mode_test::a_custom_store_that_is_not_set_is_reported_not_ignored <- same
- certificate_mode_test::only_protocols_the_runtime_knows_are_asked_for <- same (against an OpenSSL Ssl via wanted_protocols/apply_protocols)
- tls_pass_through_test::a_passed_through_tunnel_is_relayed_untouched_and_kept_out_of_the_history <- TlsPassThroughTest same
- extra Rust: proxy_server_e2e_test (6): plain HTTP to a std TcpListener origin (origin-form, bytes, MessageStore entry), CONNECT+TLS MITM to a local OpenSSL origin with the client verifying the minted leaf against the CA for 127.0.0.1, http://rustsuite/ start page + /cert/der, staged show (302 one-shot, inline, 404), upstream failure 502 + recorded error, WebSocket upgrade relayed frame by frame with a WS match-and-replace rule
- extra Rust: proxy_server_vectors_test (8): spec Appendix B.6, B.8, B.9, B.11 (all 8 outputs, secure-cookie move, non-HTML cases), B.12, B.17
- extra Rust unit tests: proxy_server (host header parse, read_head, chunked/length read_body, $n replace), certificate_authority (IP detection, DER lengths, MIME decode), history_model (rows/filter/events), proxy_tool (option table drives every switch, out-of-scope answers, intercept toggle)

## Shared changes

- crates/rustsuite-core/src/proxy/mod.rs: appended `pub mod x; pub use x::*;` for proxy_listener, certificate_authority, proxy_server, web_socket_connection, certificate_actions, history_model, proxy_tool (targeted Edit; nothing else touched)
- crates/rustsuite-core/tests/tls_pass_through_test.rs: added the relay case and a static LIST lock that serialises the two cases writing TlsPassThrough::LIST_KEY in the process-wide test store; doc comment updated. Main's copy was identical to the base, so only these additions changed
- Cargo.toml / Cargo.lock: no change in main. openssl 0.10.82 with `vendored` is already a regular, non-optional dependency there (added by another package)
- No core-group files were changed
