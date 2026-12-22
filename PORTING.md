# Porting guide: Java/Swing → Rust/GPUI

This repository is a 1:1 rewrite of the Java original
(Java 25 + Swing, ~74.5K lines + 11.7K lines of tests) in Rust with GPUI.
Behaviour, wording, layout and defaults match the Java original. When in doubt,
the Java source is the spec.

## Scope (user decision)

RustSuite keeps four tools: Proxy, Repeater, Intruder and Target (site map and scope), plus the
shell they need (main window, project files, settings, hotkeys, command palette, search window,
message editor and the event log). The scanner and its engine, issues, extensions and scripts,
session handling, Collaborator, Sequencer, Decoder, Comparer, the discovery and engagement tools,
Organizer, Logger, reports, the spider and the REST API of the Java original are not ported.

The Agent tool (the Claude API) and the MCP server are new: they have no Java original. Their logic is
`rustsuite_core::agent`, one set of tools in `agent/tools.rs` for both.

Platforms: macOS, Linux and Windows, all first-class (user decision). Code that differs per OS sits
behind `cfg(target_os = ...)`, `cfg(unix)` or `cfg(windows)` with every branch written; nothing may
assume macOS. Fixes follow `docs/porting/platforms.md`.

Name: the product is RustSuite (user decision), a rewrite of the Java original under the same licence
(AGPL-3.0, `LICENSE`; changes in `NOTICE.md`). Every user-visible name says RustSuite; the crates
are `rustsuite-*` (`rustsuite-core`, `rustsuite-ui`, `rustsuite-<tool>`, the app `rustsuite`), the
binary `rustsuite`, the data folder `~/.rustsuite`, environment variables `RUSTSUITE_*`, project
files `.rsuite`. Names of the Java original (`opensuite.*` classes, `src/opensuite/...` paths) stay.

## Toolchain

- Rust 1.100.1, pinned in `rust-toolchain.toml` (gpui-pre 0.3.15 needs it).
- UI: `gpui-kit = "=0.12.0"` — `use gpui_kit::*` is GPUI, `gpui_kit::component::*` is
  gpui-component (Table, Input/editor, Tree, TabBar, Dock, Dialog, PopupMenu, Select,
  Checkbox, Radio, Switch, Button, Tooltip, Resizable, Notification…). Its source is in
  `~/.cargo/registry/src/index.crates.io-*/gpui-component-0.12.0/src` — read it for APIs.
- macOS needs no Metal toolchain (gpui-kit turns on `runtime_shaders`).

## Crate layout

| Crate | Holds | Depends on |
|---|---|---|
| `crates/rustsuite-core` | ALL pure logic (no GPUI), one module per Java package: `core`, `proxy`, `target`, `intruder`, `repeater`, `ui` (pure helpers of the ui package: pretty printing, convert, hotkey tables, form state, recent projects…) | std + small crates |
| `crates/rustsuite-ui` | the shared UI layer of Java's `rustsuite.ui` (theme, `Ui` helpers, icons/glyphs, MessageEditor, HexView, OptionsPage, Sections, ScopeEditor, tables/trees helpers, dialogs, the `ToolModule` trait) | core, gpui-kit |
| `crates/tools/<tool>` (`rustsuite-<tool>`) | one crate per tool's UI: target, proxy, intruder, repeater, agent, issue | core, ui, gpui-kit |
| `crates/rustsuite` | the app: `main.rs`, SuiteFrame shell (title bar, menus, tool tabs, status bar), Settings dialog pages, project startup/save dialogs, wiring of every tool | everything |

Java class → Rust location:
- Pure logic of `rustsuite.<pkg>.<Class>` → `rustsuite_core::<pkg>::<class_snake>` (re-export the
  type from `<pkg>/mod.rs`, e.g. `rustsuite_core::core::HttpMessage`).
- Swing UI of `rustsuite.<pkg>.<Class>` → crate `rustsuite-<pkg>`, module `<class_snake>`.
- A Java class that mixes logic and UI is split: the logic half in core, the view in the UI crate.
  Name the logic type after the Java class, and the view after the Java class too.

## Naming

- Classes keep their names (`HttpMessage`, `LogEntry`). Files are snake_case (`http_message.rs`).
- Methods: camelCase → snake_case, getters stay bare (`bodyOffset()` → `body_offset()`,
  `setRaw` → `set_raw`, `isRequest` → `is_request`). Constants stay UPPER_SNAKE.
- Nested Java types (`HttpClient.Options`, `Param.Type`) → sibling types in the same module
  (`HttpClientOptions` or `Options` inside `http_client`, `ParamType`). Pick the shorter name
  if unambiguous and re-export it.
- Java enums → Rust enums; keep a `label()`/`Display` for user-visible text verbatim.

## Semantics

- **Bytes are the truth.** HTTP messages are `Vec<u8>`. Java's `Bytes.str`/`Bytes.bytes`
  (ISO-8859-1) are `Bytes::str(&[u8]) -> String` and `Bytes::bytes(&str) -> Vec<u8>`
  (chars above U+00FF become `?`). Java code that takes offsets into a `Bytes.str` string uses
  char index == byte index; in Rust compute such offsets on `&[u8]`, never on a UTF-8 `String`
  holding Latin-1 text (chars ≥ 0x80 are two UTF-8 bytes).
- `null` → `Option`. Java exceptions → `Result` (`anyhow::Result` in app-level code,
  `std::io::Result` where Java threw IOException) or the same fallback the Java code takes.
- Objects shared between threads (`LogEntry`, stores, `SuiteContext`, `Scope`, `Settings`) are
  `Arc<T>` with interior mutability (`parking_lot::Mutex`/`RwLock`, atomics). `synchronized`
  → a lock around the same region.
- Listeners mirror Java: a trait (or `dyn Fn`) object held as `Arc<dyn …  + Send + Sync>`;
  `add_*_listener(Arc<…>)`, `remove_*_listener(&Arc<…>)` removes by `Arc::ptr_eq`. Listeners are
  called on the thread that raised the event, as in Java. UI code never touches GPUI from a
  listener: it forwards into a channel that a GPUI task drains (see `rustsuite-ui::bridge`).
- Threads: `new Thread(r, "name")` → `std::thread::Builder::new().name(..).spawn`. Executors →
  threads/channels. Blocking sockets stay blocking (std::net + OpenSSL), like the Java.
- Timers: Swing `Timer` → GPUI `cx.spawn` + `Timer::after` in views; `ScheduledExecutor` → a
  thread with `sleep`/`recv_timeout` in core.
- `java.util.regex` → `regex` for internal patterns; user-supplied patterns (scope, match &
  replace, grep, filters) → `fancy_regex` (backreferences/look-around like Java).
- `java.util.prefs` settings → `~/.rustsuite/settings.json` (same key strings as Java); tests use
  `Settings::in_memory()`.
- Java serialization (project files, tool state) → serde. Project files keep the ProjectStore
  container (magic, framing, CRC32, record types, deflate) but record payloads are serde_json.
- Crypto: BouncyCastle → `rcgen` (CA + per-host leaf certs); JSSE → OpenSSL (`openssl`, vendored: the
  client, the proxy's MITM side, HTTP/2 through hyper over `tokio-openssl`, the browser installer's
  download; see `docs/porting/tls.md`); hashes → `sha1`, `sha2`,
  `md-5`, `hmac`; base64 → `base64`; gzip/deflate → `flate2`; brotli → `brotli-decompressor`.
- Chromium stays a child process driven over CDP (`tungstenite`).

## UI mapping (Swing → GPUI)

- A `JPanel` subclass → a view struct + `impl Render`, created with `cx.new(|cx| …)` and held
  as `Entity<T>`.
- `JTable` → `gpui_kit::component::table::{Table, TableDelegate}` (virtualised, sortable,
  resizable columns); column captions/widths/sort orders verbatim from Java.
- `JTree` → component `tree`; `JTextArea`/`JTextPane`/editors → component `input`
  (`InputState` multi-line / code editor); `JComboBox` → `select`; `JCheckBox` → `checkbox`;
  `JRadioButton` → `radio`; toggles → `switch`; `JTabbedPane` → `tab::TabBar`; `JSplitPane` →
  `resizable`; `JPopupMenu`/context menus → `menu::PopupMenu` + `context_menu`; `JOptionPane`/
  `JDialog` → `dialog` (or a new window when Java opens a separate frame); tooltips →
  `.tooltip(..)`.
- Colours, fonts, spacing come from the ported `Theme`/`Ui` in `rustsuite-ui` (same values as
  Java's `Theme.java`/`Ui.java`). Never hard-code a colour a Java class takes from `Ui`/`Theme`.

## Tests

Every Java test under `tests/` is ported to a Rust test in the crate that holds the code under
test: `tests/opensuite/<pkg>/<Name>Test.java` → `crates/<crate>/tests/<name_snake>_test.rs`, one
`#[test]` per Java test case with the same assertions. Pure-logic tests go to `rustsuite-core`.

## Gates

`cargo build --workspace`, `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`
must pass. No `todo!()`, `unimplemented!()` or stubbed behaviour in a finished port.

## Decisions for JVM-only features

- **Times**: Java `Date`/`long millis` → `i64` epoch milliseconds in data (serde-friendly), formatted
  with `chrono` (local time zone) at display time, using the Java pattern's exact output
  (e.g. `HH:mm:ss d MMM yyyy` → `%H:%M:%S %-d %b %Y`).
- **Version**: `rustsuite_core::core::VERSION` ("dev" unless `RUSTSUITE_VERSION` is set at build
  time) and `rustsuite_core::core::title()` replace `Main.VERSION`/`Main.TITLE`.
- **Project files**: same ProjectStore container; payloads are serde_json, so Java-written
  project files are not readable (they are refused with a clear message).
- **Settings**: `~/.rustsuite/settings.json`; same keys and defaults as the Java preferences.
- **What the app says it runs**: text the user sees never presents Java as what RustSuite runs.
  Where the Java text named Java, say what the port does in the Java text's words: the TLS library
  (OpenSSL) for TLS, hyper for HTTP/2, Rust paths in contributor text. Kept: the refusal of
  Java-written project files, setting keys such as `tls.java.*`, and deliberate Java-compatible
  semantics.
