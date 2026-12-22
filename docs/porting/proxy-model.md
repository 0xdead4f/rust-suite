# Port notes: proxy-model

Java files: src/opensuite/proxy/MatchReplaceRule.java, src/opensuite/proxy/ProxyRule.java, src/opensuite/proxy/InterceptQueue.java, src/opensuite/proxy/WsInterceptor.java, src/opensuite/proxy/WebSocketFrame.java, src/opensuite/proxy/HistoryFilter.java, src/opensuite/proxy/TlsPassThrough.java, src/opensuite/proxy/LocalAddresses.java, src/opensuite/proxy/StartPage.java (with the Appendix A assets, byte for byte), tests/opensuite/proxy/HistoryFilterTest.java, tests/opensuite/proxy/TlsPassThroughTest.java (3 of 4 cases), tests/opensuite/proxy/WebSocketFrameTest.java, tests/opensuite/proxy/WsMatchReplaceTest.java, tests/opensuite/proxy/StartPageTest.java

## API

Everything is in `rustsuite_core::proxy` (glob re-exported from proxy/mod.rs), plus `rustsuite_core::core::JavaPattern`.

**JavaPattern**
- Consts: UNIX_LINES, CASE_INSENSITIVE, COMMENTS, MULTILINE, DOTALL, UNICODE_CASE, UNICODE_CHARACTER_CLASS.
- `compile(re:&str, flags:u32) -> Option<fancy_regex::Regex>` (None = Java PatternSyntaxException).
- `cached(re, flags) -> Option<Arc<Regex>>`: `compile`, memoised per (pattern, flags) for rules run on every message.
- `syntax(re, flags) -> Option<String>` (the translated source).
- `replace_all(&Regex, text, literal_replacement) -> Option<String>` (Java replaceAll iteration; None on backtrack limit).

**MatchReplaceRule**
- Fields: enabled, kind (serde "type"), r#match, replace, comment, name, literal. Derives Default, Clone, Eq, Debug, serde.
- Consts: REQ_HEADER, REQ_BODY, RESP_HEADER, RESP_BODY, REQ_FIRST_LINE, TYPES[5], WS_TO_SERVER, WS_TO_CLIENT, WS_BOTH, WS_TYPES[3].
- `new(enabled, kind, match, replace, comment)`
- `shown(kind) -> String`
- `applies_to_request()`, `is_header_rule()`
- `apply_all(&[Self], &mut HttpMessage, is_request) -> anyhow::Result<()>`
- `apply_all_ws(&[Self], text, to_server) -> String`
- `defaults() -> Vec<Self>` (12 rules, all disabled)

**ProxyRule**
- Fields: enabled, boolean_op, match_item, relationship, condition. Clone and serde.
- `new(enabled, op, item, rel, cond)`
- REQUEST_ITEMS[12], RESPONSE_ITEMS[15]
- `relationships_for(item, response) -> &'static [&'static str]`
- `takes_condition(item)`
- `test(&self, &HttpService, Option<&HttpMessage> req, Option<&HttpMessage> resp, remote_ip:&str, was_intercepted, was_modified, Option<&Scope>) -> bool`
- `evaluate_chain(&[ProxyRule], <same args>) -> bool` (Java's AND/OR left fold).

**InterceptQueue** (Send+Sync; share as Arc)
- `new()`
- `set_presenter(Option<Arc<dyn InterceptPresenter>>)`
- `submit(&Arc<InterceptPending>) -> InterceptAction`: blocks the connection thread.
- `completed(&Arc<InterceptPending>)`
- `current() -> Option<Arc<InterceptPending>>`
- `pending_count()`: queued items, not counting current.
- `release_all()`: resolves everything as Forward; does not call cleared.
- `await_idle(millis) -> bool`
- Without a presenter, `submit` forwards at once but `current` stays set until `completed`.

**InterceptPending**
- `new(HttpService, HttpMessage, is_request, Option<HttpMessage>) -> Arc<Self>`; pub fields service, message, is_request, related_request.
- `resolve(InterceptAction, Option<Vec<u8>>)`, `await_action()`, `edited_bytes()`, `was_edited()`

**Other intercept types**
- `trait InterceptPresenter: Send+Sync { fn present(&self, &Arc<InterceptPending>); fn cleared(&self, &Arc<InterceptPending>); }`. It is called with the queue's reentrant monitor held, on whichever thread pumps: the submitting connection thread, or the thread calling `completed`. It may call back into the queue.
- `enum InterceptAction { Forward (default), Drop }`

**WebSocket**
- `trait WsInterceptor: Send+Sync { fn intercept(&self, Arc<WebSocketMessage>) -> WsDecision; }`
- `WsDecision { drop: bool, payload: Option<Vec<u8>> }` with `forward()`, `edit(Vec<u8>)`, `drop()`.
- `WebSocketFrame { fin, opcode:i32, payload:Vec<u8> }`
  - `read(&mut impl Read) -> io::Result<Option<Self>>` (Ok(None) = clean EOF)
  - `encode(fin, opcode, &[u8], mask:bool) -> Vec<u8>`

**HistoryFilter** (all Java fields pub; `scope: Option<Arc<Scope>>`; Clone and serde)
- `new()`/Default, `everything()`, `site_map_defaults()`, `proxy_defaults()`
- `test(&LogEntry) -> bool`: thread-safe, caches the compiled search regex.
- `is_everything()`, `summary() -> String`, `show_all()`, `copy()`, `copy_from(&other)`

**TlsPassThrough**
- LIST_KEY = "proxy.tls.passthrough", AUTO_ADD_KEY = "proxy.tls.passthrough.autoadd"
- `entries(&Settings) -> Vec<String>`, `set_entries(&Settings, &[String])`, `auto_add(&Settings) -> bool`
- `add(&Settings, &str) -> bool` (false when already covered)
- `normalise(&str) -> String`
- `matches(&[String], host, port:i32) -> bool`, `matches_entry(entry, host, port) -> bool`

**LocalAddresses and StartPage**
- `LocalAddresses::all() -> Vec<String>`: a blocking OS query.
- `StartPage::html() -> &'static str`

All types are plain data or Send+Sync. Only InterceptQueue / InterceptPending block threads (parking_lot Condvar).

## What the UI layer must do

**Proxy Intercept tab (ProxyTool)**
- Implement InterceptPresenter and register it with `queue.set_presenter(Some(Arc<...>))`.
- `present` and `cleared` run on a connection or UI thread with the queue monitor held. Do not touch GPUI state there; forward the Arc<InterceptPending> to the UI through a channel or the app executor.
- When the user acts (Forward / Drop / edited bytes): call `pending.resolve(action, edited_bytes)` and then `queue.completed(&pending)`.
- "Forward all" button and the intercept-off toggle: call `queue.release_all()`. It does not call `cleared`, so the UI must clear its editor itself.
- Show `pending_count()` for the queue size.

**InterceptRulesPanel / InterceptRuleDialog**
- Item combo: `ProxyRule::REQUEST_ITEMS` or `RESPONSE_ITEMS`.
- Relationship combo: `relationships_for(item, response)`.
- Disable the condition field when `!takes_condition(item)`.

**MatchReplacePanel (HTTP and WebSocket tables)**
- Type column text: `MatchReplaceRule::shown(kind)`.
- Type combos: `TYPES` (HTTP) and `WS_TYPES` (WebSocket).
- "Restore defaults": `MatchReplaceRule::defaults()`.

**FilterDialog and filter bar (Proxy HTTP history, Target site map)**
- Edit the pub fields of a HistoryFilter.
- Bar text: `summary()`; highlight it when `!is_everything()`.
- "Show all": `show_all()`. Defaults: `proxy_defaults()` / `site_map_defaults()`.
- Apply/cancel: `copy()` / `copy_from()`.
- Set `filter.scope = Some(Arc<Scope>)` before filtering rows with `test(&LogEntry)`.

**TlsPassThroughPanel**
- List: `TlsPassThrough::entries(&settings)`. Save: `set_entries`. Add button: `add`, which returns false for duplicates or covered entries.
- Auto-add checkbox: bound to settings key `TlsPassThrough::AUTO_ADD_KEY`.

**ListenerDialog**
- "Specific address" combo: `LocalAddresses::all()`. It is a blocking OS query; run it off the UI thread when the dialog opens.

**For the ProxyServer / WebSocketConnection ports (not in this scope)**
- HTTP rewriting: `MatchReplaceRule::apply_all`; treat Err as the Java exception path.
- WebSocket text: `apply_all_ws`.
- Intercept decision: `ProxyRule::evaluate_chain`, then `InterceptQueue::submit` and afterwards `completed`, as in Java.
- Pass-through: `TlsPassThrough::matches(&entries, host, port)`, plus `auto_add` / `add` on a certificate refusal.
- Serve `StartPage::html()` at http://rustsuite/.
- Frames: `WebSocketFrame::read` / `encode`.
- Call `WsInterceptor::intercept` on the connection thread. The UI implementation blocks until the user decides and returns `WsDecision::forward()`, `edit(bytes)` or `drop()`, marshalling to GPUI through channels.

## Deviations from the Java

- Nested Java types are flat Rust types, since Rust has no nested types: InterceptQueue.Action -> InterceptAction, InterceptQueue.Pending -> InterceptPending, InterceptQueue.Presenter -> trait InterceptPresenter, WsInterceptor.Decision -> WsDecision.
- Renames forced by keywords or overloads: MatchReplaceRule.type -> `kind` (serde name "type"); match -> `r#match` (serde "match"); Pending.await() -> `await_action()`; TlsPassThrough's two `matches` overloads -> `matches(&[String], host, port)` plus `matches_entry(entry, host, port)`, which was package-private in Java and is pub in Rust. camelCase -> snake_case throughout.
- File names follow the codebase convention of the Java class name in snake_case (tls_pass_through.rs, web_socket_frame.rs, match_replace_rule.rs, ws_interceptor.rs). They do not follow the paths in the spec 7.x test headers (core::proxy::tls_passthrough, ws::frame, match_replace).
- Serialization: Java uses binary java.io.Serializable, which Rust cannot read. The structs derive serde with #[serde(default)]. MatchReplaceRule keeps the Java field names (type, match, ...). ProxyRule and HistoryFilter use snake_case keys (boolean_op, match_item, in_scope_only, ...). HistoryFilter.scope and the compiled-pattern cache are #[serde(skip)], as they were transient in Java.
- ProxyRule defaults follow the Java source: enabled true, booleanOp "or", matchItem "URL", relationship "matches", condition "". The spec text says matchItem "" and relationship "".
- ProxyRule::test and evaluate_chain take `&HttpService`, not an Option. Java's null-svc branches (domain name -> "", protocol -> false, ...) cannot be expressed; callers always have a service. remote_ip is `&str`, with "" standing for Java null.
- MatchReplaceRule::apply_all takes `&mut HttpMessage` and returns anyhow::Result<()>. Java mutated the message and could throw StringIndexOutOfBoundsException when inserting a header into a head shorter than 2 chars. The port returns Err("begin 0, end {n-2}, length {n}") at the same point, and the caller must treat it as the Java exception path. A null message (Java NPE) cannot be expressed.
- Regex execution uses core JavaPattern over fancy_regex. If fancy_regex hits its backtrack limit, that is handled like Java's caught exception: MatchReplaceRule falls back to a case-sensitive literal replace, and ProxyRule/HistoryFilter take the same fallback they use for an invalid pattern. Java would instead keep running, or die with an uncaught StackOverflowError.
- JavaPattern gaps, where the pattern is treated as invalid so the Java invalid-pattern fallbacks apply: Unicode blocks (\p{InBasicLatin}, block=), \X, javaJavaIdentifier*/javaUnicodeIdentifier*/javaIdentifierIgnorable, and Is-prefixed POSIX-style binary properties (\p{IsAlnum}, IsBlank, IsGraph, IsPrint, IsWord). Under UNICODE_CHARACTER_CLASS, property names are passed straight to fancy_regex. Unicode case-insensitive matching inside classes uses the engine's simple case folding, an approximation. \b and \B follow JDK 19+ (ASCII word chars); JDK 17 differs on non-ASCII.
- Rust threads cannot be interrupted, so there is no InterruptedException path. In Java, submit returned FORWARD if interrupted while queueing, Pending.await returned the current action early, and awaitIdle returned false. await_idle uses a monotonic clock instead of currentTimeMillis.
- InterceptPending owns clones of the service, message and related request instead of sharing Java references. A pending item's identity is Arc::ptr_eq.
- Java's default-locale toLowerCase() (TlsPassThrough host/pattern, ProxyRule and HistoryFilter lowercase paths) is replaced by the locale-independent str::to_lowercase. This only differs under locales such as Turkish.
- Only ASCII digits are accepted for the TlsPassThrough port suffix and the ProxyRule IP-range compare. Java's Character.isDigit and Integer.parseInt also accept other BMP Nd digits. The limit comes from core java_parse_int, which uses char::to_digit.
- WebSocketFrame::read grows the payload buffer as bytes arrive (take + read_to_end, marked with a ponytail comment) instead of allocating the declared length up front as Java's new byte[len] did. Results and error texts are the same: "unexpected end of WebSocket stream" as an UnexpectedEof error, and "frame too large". A clean EOF returns Ok(None), where Java returned null. The mask key comes from rand::random::<[u8;4]>() (ThreadRng, a CSPRNG) instead of new SecureRandom().
- StartPage::html() takes no arguments. Java's html(port, caPem) ignored both. The page is a compile-time &'static str built with concat!, byte-identical to Java (4447 bytes, SHA-256 checked).
- LocalAddresses on unix uses getifaddrs (nix) and reproduces the JDK's order: an IPv4 pass then an IPv6 pass, with each new interface and each address prepended. It uses IFF_UP|IFF_RUNNING for isUp(), clears the KAME scope on BSD and macOS, and writes IPv6 as 8 uncompressed lowercase hex groups plus %ifname. The output was verified identical to JDK 17 on this Mac. On Linux the JDK reads IPv6 from /proc/net/if_inet6, so the IPv6 order there may differ. Off unix (Windows) sysinfo is used: interfaces in name order and no up check.
- HistoryFilter keeps its compiled search regex in an internal Mutex cache, which was transient fields in Java. Clone gives an empty cache. scope is Option<Arc<Scope>>.

## Open issues

- TlsPassThroughTest "a passed-through tunnel is relayed untouched and kept out of the history" is not ported. It needs ProxyServer (TLS tunnel relay and history), which is outside the proxy-model scope; port it with the ProxyServer scope against TlsPassThrough::matches/add/auto_add.
- JavaPattern does not support Unicode blocks (\p{InX}/block=), \X, the javaJavaIdentifier*/javaUnicodeIdentifier*/javaIdentifierIgnorable properties, or Is-prefixed POSIX binary properties (IsAlnum/IsBlank/IsGraph/IsPrint/IsWord). Such patterns are treated as invalid, so the Java invalid-pattern fallbacks apply. Unicode-CI class folding is approximate.
- LocalAddresses parity was verified only on macOS (identical to JDK 17, 13 addresses). The Linux IPv6 order and the Windows sysinfo path (name order, no up check) are unverified. Non-mac cfgs cannot be compile-checked on this machine, although the sysinfo path is compiled and type-checked on mac.
- Unicode (non-ASCII Nd) digits in TlsPassThrough ports and ProxyRule IP ranges are not accepted, because core java_parse_int is ASCII-only. A fix belongs in the shared core helper if ever needed.

## Tests

- history_filter_test::the_site_map_starts_the_way_the_reference_does <- HistoryFilterTest "the site map starts the way the reference does"
- history_filter_test::the_proxy_history_starts_the_way_the_reference_does <- HistoryFilterTest "the proxy history starts the way the reference does"
- history_filter_test::scope_annotations_and_the_clear_text <- HistoryFilterTest "scope, annotations and the clear text"
- history_filter_test::extension_lists_only_apply_when_switched_on <- HistoryFilterTest "extension lists only apply when switched on"
- history_filter_test::a_copy_carries_every_setting <- HistoryFilterTest "a copy carries every setting"
- tls_pass_through_test::an_entry_covers_its_host_on_every_port_or_one_port_when_given <- TlsPassThroughTest "an entry covers its host on every port, or one port when given"
- tls_pass_through_test::wildcards_cover_subdomains_and_star_dot_covers_the_bare_domain_too <- TlsPassThroughTest "wildcards cover subdomains, and *. covers the bare domain too"
- tls_pass_through_test::the_list_is_stored_in_settings_tidied_and_free_of_duplicates <- TlsPassThroughTest "the list is stored in settings, tidied and free of duplicates"
- web_socket_frame_test::a_masked_text_frame_round_trips_to_the_same_payload <- WebSocketFrameTest "a masked text frame round-trips to the same payload"
- web_socket_frame_test::an_unmasked_frame_round_trips_to_the_same_payload <- WebSocketFrameTest "an unmasked frame round-trips to the same payload"
- web_socket_frame_test::the_16_bit_and_64_bit_length_encodings_round_trip <- WebSocketFrameTest "the 16-bit and 64-bit length encodings round-trip"
- web_socket_frame_test::masking_actually_obscures_the_payload_on_the_wire <- WebSocketFrameTest "masking actually obscures the payload on the wire"
- ws_match_replace_test::a_rule_for_both_directions_rewrites_either_way <- WsMatchReplaceTest "a rule for both directions rewrites either way"
- ws_match_replace_test::a_directional_rule_leaves_the_other_direction_alone <- WsMatchReplaceTest "a directional rule leaves the other direction alone"
- ws_match_replace_test::disabled_and_blank_rules_are_skipped <- WsMatchReplaceTest "disabled and blank rules are skipped"
- ws_match_replace_test::rules_apply_in_order_and_a_bad_regex_falls_back_to_a_literal_match <- WsMatchReplaceTest "rules apply in order and a bad regex falls back to a literal match"
- start_page_test::it_is_a_banner_four_columns_that_each_lead_somewhere_and_the_certificate_at_the_foot <- StartPageTest "it is a banner, four columns that each lead somewhere, and the certificate at the foot"
- start_page_test::it_loads_nothing_from_anywhere_else <- StartPageTest "it loads nothing from anywhere else"
- start_page_test::it_is_byte_for_byte_the_java_page <- NEW golden test (spec 7.8 / Appendix A.1): 4447 bytes and the SHA-256 of the page the Java class writes
- NEW unit golden tests core::java_pattern::tests (5): case_folding_is_ascii_unless_unicode_case, classes_and_escapes_keep_java_meanings, dot_and_dollar_stop_at_carriage_returns, replacements_are_literal_and_follow_java_iteration, what_java_refuses_does_not_compile (vectors from about 11.6K pattern/text checks run against JDK 17)
- NEW unit golden tests proxy::match_replace_rule::tests (14): a_bad_pattern_falls_back_to_a_case_sensitive_literal_replace, body_rule_keeps_content_length, defaults_are_twelve_disabled_rules (also pins the serde names type/match), first_line_rule, head_without_blank_line, header_remove_adjacent, header_remove_and_remove_last, insertion_into_a_tiny_head_fails_as_java_threw, literal_rule_case_insensitive, match_replace_header_insert_glues, replacement_is_literal, shown_types, stock_hsts_and_xss_rules, ws_replacement_literal_dollar (spec B.1/B.7)
- NEW unit golden tests proxy::proxy_rule::tests (8): chain_left_fold, content_type_and_bad_regex, file_extension_rule_table, ip_range (vectors from running the Java class), params_rule, proxy_rule_cookie_absent_is_null, relationships_for, response_side_items
- NEW unit tests proxy::intercept_queue::tests (3): a_presenter_may_call_back_into_the_queue, no_presenter_forwards_but_keeps_current_until_completed, one_message_at_a_time_in_order_with_edits
- NEW unit golden tests: proxy::history_filter::tests::{extension_lists_split_on_commas_and_spaces, summary_vectors} (B.3), proxy::tls_pass_through::tests::tls_passthrough_vectors (B.5), proxy::web_socket_frame::tests::{ws_encode_vectors (B.10), read_errors_are_worded_as_java}, proxy::local_addresses::tests::local_addresses_shape (B.16; the full list was also checked identical to JDK 17 output on this Mac, 13 addresses)

## Shared changes

- crates/rustsuite-core/Cargo.toml (targeted edit): appended at the end: [target."cfg(unix)".dependencies] nix = { version = "0.32", features = ["net"] }. LocalAddresses uses it for getifaddrs. 0.32 was picked because nix 0.32.0 was already locked through zip 9.9.0, so no new crate is compiled.
- Cargo.lock (workspace root, updated by cargo): rustsuite-core now lists "nix", and nix 0.32.0 now lists "memoffset" (needed by the net feature). Both packages were already locked, so no new packages.
- crates/rustsuite-core/src/core/mod.rs: appended `pub mod java_pattern;` and `pub use java_pattern::*;` at the end. Nothing else touched.
- NEW core-group file crates/rustsuite-core/src/core/java_pattern.rs (additive): `JavaPattern` translates java.util.regex.Pattern to fancy_regex 0.16. It handles the flags, Java line terminators for . ^ $, ASCII-only case folding unless UNICODE_CASE, Java \p{..} property names including java* and the CASE_INSENSITIVE widening of Lu/Ll/Lt, Java class quirks and the JDK 19+ ASCII \b. replace_all does a literal replacement with Java's iteration. The existing java_regex.rs is untouched.
- crates/rustsuite-core/src/proxy/mod.rs: appended 9 `pub mod x; pub use x::*;` pairs after the browser agent's lines: history_filter, intercept_queue, local_addresses, match_replace_rule, proxy_rule, start_page, tls_pass_through, web_socket_frame, ws_interceptor. The browser lines are unchanged.
