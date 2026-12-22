# Native web vulnerability checks in Rust inside an intercepting proxy

## Which Rust crates or projects can be used as a library?

### Takeaway
No mature, embeddable Rust "web scanner library" was found. Dalfox v3 is a binary whose library target is explicitly not a public API and always builds its own `reqwest` client. The most reusable find is source code, not a crate: **brainproxy** (Apache-2.0, Rust) already contains a Rust port of 68 active and 60 passive ZAP rules plus a Nuclei-template subset engine, but it is only two months old.

### Cited Findings

**Dalfox v3 (verified in source, commit 087a360, Dec 2026)**
- Version 3.3.0, MIT, released 2026-11-08; `has_lib` is true for all 3.x versions; about 117,000 lines of code; first Rust release 3.0.0 on 2026-05-25 — [crates.io API](https://crates.io/api/v1/crates/dalfox)
- The crate documentation says: "This crate ships as a binary", and what is `pub` is "not a curated API"; callers should treat it as internal — [src/lib.rs](https://github.com/hahwul/dalfox/blob/087a360f5420b8adb16d51e08e13d428c3c8802a/src/lib.rs)
- It can accept a given request: `parse_raw_http_request(raw: &str) -> Result<Target, …>` is public, and `Target` has public `url`, `method`, `data`, `headers`, `cookies`, `proxy` and `insecure` fields — [src/target_parser/mod.rs](https://github.com/hahwul/dalfox/blob/087a360f5420b8adb16d51e08e13d428c3c8802a/src/target_parser/mod.rs)
- It cannot accept a custom HTTP client: `run_scanning(target, args, handles)` calls `build_client_or_default()` internally, and that returns a `reqwest::Client` — [src/scanning/mod.rs](https://github.com/hahwul/dalfox/blob/087a360f5420b8adb16d51e08e13d428c3c8802a/src/scanning/mod.rs)
- Counters, rate limiter and WAF back-off use process-wide statics, with task-local overrides used by its own server and MCP runners — [src/lib.rs](https://github.com/hahwul/dalfox/blob/087a360f5420b8adb16d51e08e13d428c3c8802a/src/lib.rs)
- Non-optional dependencies include `reqwest` 0.13 with `rustls`+`ring`, `axum`, `clap`, `indicatif`, `rmcp`, `scraper`, five `oxc_*` crates and `rsa`; there are no Cargo features to switch them off; edition 2024, Rust 1.93 — [Cargo.toml](https://github.com/hahwul/dalfox/blob/087a360f5420b8adb16d51e08e13d428c3c8802a/Cargo.toml)
- `Cargo.lock` lists 358 packages (counted; includes dev-dependencies) — [Cargo.lock](https://github.com/hahwul/dalfox/blob/main/Cargo.lock)
- Release archives are about 6.4–7.3 MB compressed per platform — [release v3.3.0](https://github.com/hahwul/dalfox/releases/tag/v3.3.0)
- Dalfox does not run a browser. Its "V" (vulnerable) result means the payload was found at an executable position in a DOM tree parsed from a real response — [detection model](https://github.com/hahwul/dalfox/blob/main/docs/content/guide/detection-model.md)

**brainproxy (verified in source, commit 178096b, Dec 2026)**
- Apache-2.0, created 2026-10-16, v0.11.1 on 2026-12-15, 24 stars, roughly 970 commits, two main human contributors — [repository](https://github.com/r4nd0mth1ngs/brainproxy)
- NOTICE names the origin: passive rules ported from ZAP `pscanrules`, active rules from `ascanrules`/`ascanrulesBeta`, helpers from `commonlib`, and the Retire.js database — [NOTICE](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/NOTICE)
- 75 active rules, 68 of them ported from ZAP — [ACTIVE_RULES.md](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/ACTIVE_RULES.md)
- 60 passive rules ported from ZAP add-ons (52 + 1 + 5 + 1 + 1) — [PASSIVE_RULES.md](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/PASSIVE_RULES.md)
- Rules sit behind two small traits: `ActiveRule` (`id`, `name`, `alerts`, `scope`, `async scan(&Cx)`) and `PassiveRule` (`scan(&Message, &mut Vec<Finding>)`) — [active/mod.rs](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/active/mod.rs), [scan/mod.rs](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/mod.rs)
- The 13 core active rules and their helpers call only about 15 distinct `Cx` methods (`send_payload`, `base_response`, `point`, `report`, `strength`, `stopped`, …; counted by grep) — [rules folder](https://github.com/r4nd0mth1ngs/brainproxy/tree/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/active/rules)
- It carries its own lenient HTML tokenizer, HTML context analyser and response comparison, so these rules need no HTML parser crate — [params/common.rs](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/active/rules/params/common.rs)
- `brainproxy` and `brainproxy-core` are not on crates.io (API returned "not found", 2026-12-22) — [crates.io API](https://crates.io/api/v1/crates/brainproxy-core)

**Nuclei template engines in Rust**

| Project | Licence | Latest | Maturity signal |
|---|---|---|---|
| brainproxy `checks` module | Apache-2.0 | v0.11.1, 2026-12-15 | By its own docs loads 9,139 of 11,690 HTTP templates (Oct 2026), about 10,400 with an out-of-band listener and credentials — [CHECKS.md](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/CHECKS.md) |
| `nuclei-run` | MIT on crates.io; no licence detected on GitHub | 1.0.1, 2026-09-07 | Self-described "experimental", 48 downloads, 2 versions — [crates.io](https://crates.io/crates/nuclei-run), [GitHub](https://github.com/dev-celestia/nuclei-run) |
| `rust_nuclei` | MIT | pushed 2026-12-04 | HTTP subset with an egui desktop app, 3 stars — [GitHub](https://github.com/zihaoc689-maker/rust_nuclei) |
| `rune-matchers` | MIT | 0.1.0, 2026-11-13 | Matcher/extractor library only, 10 downloads — [crates.io](https://crates.io/crates/rune-matchers) |
| `noctis` | MIT | 1.0.0, 2026-12-20 | Own YAML format, binary only (no library target) — [crates.io](https://crates.io/crates/noctis) |

- What brainproxy's subset leaves out: `self-contained`, JavaScript `flow`, `xpath` extractors, regexes with lookaround or backreferences, `race`, `fuzzing`, headless and non-HTTP protocols — [CHECKS.md](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/CHECKS.md)
- Size of that engine: 4,753 lines in six files including tests, of which `rule.rs` + `dsl.rs` + `mod.rs` are about 2,800 non-comment lines (counted) — [checks folder](https://github.com/r4nd0mth1ngs/brainproxy/tree/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/checks)

**Other Rust scanners, 2024–2026**
- **Lonkero** 3.7.3 (2026-03-02): has a library target, but the crate licence is "non-standard" and its readme says "This software is proprietary" — [crates.io](https://crates.io/crates/lonkero)
- **BurpCraft** (MIT, created 2026-11-05, 15 stars): Rust proxy with a compact active scanner and a BCheck-subset interpreter; not on crates.io — [GitHub](https://github.com/BurpCraft/burpcraft)
- **ApiHunter** 0.1.2 (2026-04-02): API posture checks (CORS, CSP, GraphQL, JWT); 99 downloads — [crates.io](https://crates.io/crates/apihunter)

**Secret detection**

| Crate | Licence | Latest | Notes |
|---|---|---|---|
| `rustleaks-core` | MIT AND BSD-3-Clause AND Apache-2.0 | 0.4.0, 2026-12-09 | Synchronous, byte-based library; the manifest lists only Rust crates (`regex-automata`, `aho-corasick`, …) and no native library; bundles gitleaks' 222 rules plus 326 more (counted); pre-1.0, 2 GitHub stars — [Cargo.toml](https://github.com/joshgarnett/rustleaks/blob/HEAD/crates/rustleaks-core/Cargo.toml), [README](https://github.com/joshgarnett/rustleaks) |
| `kingfisher-scanner` / `-rules` | Apache-2.0; rules crate is "Apache-2.0 AND MIT AND CC-BY-SA-4.0" | 6.0.0 / 5.0.0, 2026-12-21 | Backed by MongoDB, very active, frequent major versions; depends on the native Vectorscan library and `aws-lc-rs` — [rules Cargo.toml](https://github.com/mongodb/kingfisher/blob/HEAD/crates/kingfisher-rules/Cargo.toml) |
| `secrets-scanner` | MIT | 0.2.3, 2026-08-13 | 0 GitHub stars — [crates.io](https://crates.io/crates/secrets-scanner) |
| Nosey Parker | Apache-2.0 | 0.24.0, 2025-05-08 | Repository archived — [GitHub](https://github.com/praetorian-inc/noseyparker) |

**Vulnerable JavaScript libraries**
- No Retire.js crate exists under `retire-js` or `retirejs`; the crate named `retire` is a retirement-savings simulator — [crates.io](https://crates.io/crates/retire)
- brainproxy's `vulnerable_js.rs` is a working Rust reader for the Retire.js database: 385 non-test lines, about 25 ms per 1 MB of script by its own comment. It rewrites the few patterns that need lookaround, because the `regex` crate has none — [vulnerable_js.rs](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/passive/rules/content/vulnerable_js.rs)

**Building blocks (all actively released)**
- `scraper` 0.29.0 (ISC, 2026-10-21) — [crates.io](https://crates.io/crates/scraper); `html5ever` 0.40.1 (MIT OR Apache-2.0, 2026-09-14) — [crates.io](https://crates.io/crates/html5ever); `lol_html` 3.0.3 (BSD-3-Clause, 2026-10-28) — [crates.io](https://crates.io/crates/lol_html); `oxc_parser` 0.164.0 (MIT, 2026-12-21) — [crates.io](https://crates.io/crates/oxc_parser); `aho-corasick` 1.1.5 (Unlicense OR MIT, 2026-08-03) — [crates.io](https://crates.io/crates/aho-corasick)

### Inferences
- Embedding Dalfox as a crate is a poor fit. It would add a second TLS stack (rustls/ring beside OpenSSL), a web server and an MCP server, and its traffic would bypass the host's client, scope rules and history.
- If deep XSS scanning is wanted later, running Dalfox as an optional external tool with its proxy setting pointed at the host's own proxy would keep requests visible in history. Not tested.
- brainproxy's rules look portable: the host needs an adapter for about 15 methods rather than a new engine. Each ported rule still needs review, because the project is young and its detection quality was not independently verified.
- For secrets, `rustleaks-core` or the plain gitleaks rule file fits a small build better than Kingfisher, which brings native code.

### Gaps
- No code was compiled or run. Build time and final binary growth for Dalfox or any other crate are unmeasured; lock-file and archive sizes are only proxies.
- `git clone` from GitHub failed in this environment, so sources were read as raw files.

## Which rule sets can be reused as data, and is the licence compatible with AGPL-3.0?

### Takeaway
ZAP (Apache-2.0), Retire.js (Apache-2.0), nuclei-templates, gitleaks, SecLists and PayloadsAllTheThings (MIT) can be used with attribution. sqlmap (GPL-2.0-or-later) can be combined by choosing GPLv3, but those parts stay GPLv3. Wapiti's licence is ambiguous (GPLv2 in the metadata, "or later" in source headers).

### Cited Findings

**Compatibility rules**
- GNU: Apache 2.0 is "compatible with version 3 of the GNU GPL"; the Expat (MIT) licence and the modified BSD licence are GPL-compatible; LGPLv3 is compatible with GPLv3 — [GNU licence list](https://www.gnu.org/licenses/license-list.html)
- GNU: GPLv2 alone is not compatible with GPLv3; code that allows "later versions" can be used under GPLv3. The AGPL "is not compatible with GPLv2" — [GNU licence list](https://www.gnu.org/licenses/license-list.html)
- AGPL-3.0 section 13 gives permission "to link or combine any covered work with a work licensed under version 3 of the GNU General Public License"; the combined GPL part "will remain governed by version 3 of the GNU General Public License" — [AGPL-3.0 text, SPDX](https://spdx.org/licenses/AGPL-3.0-or-later.html)
- Apache Foundation: "Apache 2 software can therefore be included in GPLv3 projects", one direction only — [apache.org](https://www.apache.org/licenses/GPL-compatibility.html)
- CC BY-SA 4.0 is one-way compatible with GPLv3; the page does not mention AGPLv3 — [Creative Commons](https://creativecommons.org/share-your-work/licensing-considerations/compatible-licenses/)

**Rule sets**

| Set | Licence (verified) | Size (counted 2026-12-22) | With AGPL-3.0 (inferred from the rules above) |
|---|---|---|---|
| ZAP rules | Apache-2.0 — [repo](https://github.com/zaproxy/zap-extensions) | 48 active, 55 passive release rules; 23 and 6 beta | Yes; keep notices and NOTICE |
| nuclei-templates | MIT — [repo](https://github.com/projectdiscovery/nuclei-templates) | 12,442 YAML files under `http/`, 33.8 MB; 252 under `dast/` | Yes |
| Retire.js database | Apache-2.0 — [repo](https://github.com/RetireJS/retire.js) | 80 libraries, 835 vulnerability entries; about 640 KB (`jsrepository.json`) — [data](https://github.com/RetireJS/retire.js/tree/master/repository) | Yes |
| gitleaks rules | MIT — [repo](https://github.com/gitleaks/gitleaks) | 222 rules, 98 KB — [gitleaks.toml](https://github.com/gitleaks/gitleaks/blob/master/config/gitleaks.toml) | Yes |
| SecLists | MIT — [licence](https://github.com/danielmiessler/SecLists/blob/master/LICENSE) | not counted | Yes |
| PayloadsAllTheThings | MIT — [licence](https://github.com/swisskyrepo/PayloadsAllTheThings/blob/master/LICENSE) | not counted | Yes |
| PortSwigger BChecks | LGPL-3.0 — [repo](https://github.com/PortSwigger/BChecks) | 268 `.bcheck` files | Yes; LGPL terms stay on the files |
| sqlmap | GPL "Version 2 (or later)" with clarifications — [LICENSE](https://github.com/sqlmapproject/sqlmap/blob/master/LICENSE) | 187 error patterns in 31 DBMS groups — [errors.xml](https://github.com/sqlmapproject/sqlmap/blob/master/data/xml/errors.xml) | Yes via GPLv3 and AGPL section 13; that part stays GPLv3 |
| Wapiti | LICENSE and package metadata say GPLv2 — [pyproject.toml](https://github.com/wapiti-scanner/wapiti/blob/master/pyproject.toml); the source header checked says "version 2 … or (at your option) any later version" — [mod_sql.py](https://github.com/wapiti-scanner/wapiti/blob/master/wapitiCore/attack/mod_sql.py) | Payload `.ini` files of 6–22 KB, without a licence header — [data](https://github.com/wapiti-scanner/wapiti/tree/master/wapitiCore/data/attacks) | Unclear for the data files; ask upstream or avoid |
| secrets-patterns-db | CC-BY-SA-4.0 — [repo](https://github.com/mazen160/secrets-patterns-db) | not counted | Unclear; avoid |

- sqlmap states that it treats an application as a derived work if it "Reads or includes sqlmap copyrighted data files" — [LICENSE](https://github.com/sqlmapproject/sqlmap/blob/master/LICENSE)
- ZAP's own SQL error list (inside `SqlInjectionScanRule`, Apache-2.0) covers about 18 database groups, so sqlmap's list is not strictly needed — [SqlInjectionScanRule.java](https://github.com/zaproxy/zap-extensions/blob/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/SqlInjectionScanRule.java)

### Inferences
- The simplest clean choice is ZAP logic and patterns + Retire.js data + gitleaks rules: only Apache-2.0 and MIT, all small enough to embed (under 1 MB together, by the file sizes above).
- Taking sqlmap data is allowed on this reading, but it creates a mixed-licence binary for a modest gain.
- nuclei-templates is too large to embed. If used, it should be an optional download, as brainproxy does.

### Gaps
- The GNU GPL FAQ with the full compatibility matrix returned HTTP 403/429 and was not read. The conclusions rest on the GNU licence list, the AGPL text and the Apache page.
- This is a reading of licence texts, not legal advice. Whether sqlmap's added "clarifications" bind a GPLv3 user was not resolved.

## How do comparable lightweight proxies handle scanning?

### Takeaway
Caido does what is proposed here: a small open-source (MIT, TypeScript) scanner plugin with 72 checks, about 7,500 code lines in total, passive by default and active on selected requests. Several 2026 Rust proxies now have built-in scanners too, ranging from one 355-line file to a full port of the ZAP rules.

### Cited Findings

**Caido scanner (verified in source, commit 9cf89b7, 2026-12-05)**
- MIT, TypeScript, v1.1.0 on 2026-12-05 — [caido-community/scanner](https://github.com/caido-community/scanner). The Caido application repository itself holds releases, wiki and roadmap and has no licence file detected — [caido/caido](https://github.com/caido/caido)
- Caido calls it its "official vulnerability detection engine". Passive scanning is on by default for in-scope proxied traffic, active scans run on requests the user selects, and there are presets and rate limits — [Caido docs](https://docs.caido.io/app/tutorials/scanner)
- 72 registered checks (counted): 30 active, 28 passive, and 14 regex-only secret checks — [checks/index.ts](https://github.com/caido-community/scanner/blob/9cf89b767a2bb9bd1dfa4dc4a72eb53b29b9687c/packages/backend/src/checks/index.ts)
- Active classes include reflected XSS, MySQL error-based SQLi, time-based SQLi, SSTI, command injection, path traversal, open redirect, CORS, host header injection, GraphQL and exposed files (`.env`, `.git/config`, Spring actuator). No dedicated SSRF, CRLF or boolean-based SQLi check is registered — [checks/index.ts](https://github.com/caido-community/scanner/blob/9cf89b767a2bb9bd1dfa4dc4a72eb53b29b9687c/packages/backend/src/checks/index.ts)
- Check design: metadata (type, severities, min/max requests, `dependsOn`, `skipIfFoundBy`), a `when` filter, a `dedupeKey`, and small steps that each send about one request so a scan can be stopped quickly — [README](https://github.com/caido-community/scanner/blob/9cf89b767a2bb9bd1dfa4dc4a72eb53b29b9687c/README.md)
- A regex secret check is about 25 lines — [aws-key-disclosure](https://github.com/caido-community/scanner/blob/9cf89b767a2bb9bd1dfa4dc4a72eb53b29b9687c/packages/backend/src/checks/aws-key-disclosure/index.ts)
- False-positive lesson: version 1.0.4 (2025-10-15) temporarily disabled the two cookie-flag checks "because they produce a lot of false positives" — [CHANGELOG](https://github.com/caido-community/scanner/blob/main/CHANGELOG.md)

**Others**
- **Burp BChecks**: plain-text language with one `given … then` block; scopes are `host`, `path`, `request`, `response` and typed insertion points; it supports `run for each`, `send payload` (append or replace), regex and `differs from` conditions, out-of-band interactions and `report issue` — [definition reference](https://portswigger.net/burp/documentation/scanner/bchecks/bcheck-definition-reference)
- **BurpCraft** implements a subset of that language in Rust (749 lines including comments and tests, MIT) — [bcheck.rs](https://github.com/BurpCraft/burpcraft/blob/f8a38c95786b2706e250550f259ae93a3955f79c/src/security/bcheck.rs)
- **BurpCraft** active checks: 355 code lines cover SQLi (error, boolean, time), reflected and stored XSS, XXE, traversal, SSTI, redirect, header injection, command injection and out-of-band probes — [checks.rs](https://github.com/BurpCraft/burpcraft/blob/f8a38c95786b2706e250550f259ae93a3955f79c/src/scan/checks.rs)
- **SecureSuite** (Rust, AGPL-3.0, v0.1.0 on 2026-11-14): claims an "~11 MB native binary" and says its active scanner is "narrow today": error-based SQLi and reflected XSS — [GitHub](https://github.com/secureline-io/securesuite)
- **Hetty** (Go, MIT): the feature list has no scanner; last release v0.7.0, 2022-03-29 — [GitHub](https://github.com/dstotijn/hetty)
- **mitmproxy** (MIT): no scanner in the core that was found; a contributed add-on of 546 lines tests visited pages for XSS and error-based SQLi, using one marker payload with special characters between two unique strings — [xss_scanner.py](https://github.com/mitmproxy/mitmproxy/blob/main/examples/contrib/xss_scanner.py)
- **Open Suite** (Java, AGPL-3.0, created 2026-10-19): takes the opposite route and bundles the ZAP engine, a Java runtime and a browser — [GitHub](https://github.com/open-web-security/open-suite)

### Inferences
- Design points worth copying: passive on by default and in-scope only; active only on chosen requests; a declared request budget per check; a dedupe key per host/path/parameter; one cancellable request per step; skip a slow check when a faster one already found the issue.
- Code checks first, a declarative format later. Caido ships 72 checks with no custom language, and BCheck or Nuclei support adds roughly 750 to 4,700 lines.

### Gaps
- Bambdas were not studied beyond their repository: a Java collection, LGPL-3.0 — [PortSwigger/bambdas](https://github.com/PortSwigger/bambdas).
- No independent accuracy benchmark was found for Caido's scanner, BurpCraft or brainproxy.

## What does a minimal high-value check list look like, and how does each check work reliably?

### Takeaway
About 16 passive rules, secrets, vulnerable JavaScript and 13 active rules cover all the requested classes. In the existing Rust port that is roughly 7,600 non-test lines including shared helpers. A much simpler active-only version is possible in under 1,000 lines (BurpCraft), with weaker false-positive control.

### Cited Findings

**Effort indicator** (counted; "code" excludes comments, blank lines and Java imports)

| Set | ZAP (Java) | Rust port in brainproxy, non-test |
|---|---|---|
| 16 passive rules: CSP (2), HSTS, clickjacking, `nosniff`, cookie flags (3), CORS, version headers (3), error pages (2), private IPs, mixed content | 3,685 lines / 2,437 code | 1,916 |
| Secrets + vulnerable JavaScript | — | 610 (plus data) |
| 13 active rules (table below) | 7,408 lines / 5,027 code | 3,014 |
| Shared helpers | separate library | about 620 passive, 1,418 active |

- Sources: [ZAP commit 219e3b1](https://github.com/zaproxy/zap-extensions/tree/219e3b134373f7b8feb99983ce5da0ba843be252/addOns), [brainproxy commit 178096b](https://github.com/r4nd0mth1ngs/brainproxy/tree/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan)
- For comparison, Caido's eight matching active checks total 1,755 code lines of TypeScript — [checks folder](https://github.com/caido-community/scanner/tree/9cf89b767a2bb9bd1dfa4dc4a72eb53b29b9687c/packages/backend/src/checks)

**Active checks: method and false-positive control**

ZAP files are under [`ascanrules`](https://github.com/zaproxy/zap-extensions/tree/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules) (SSRF and CORS under [`ascanrulesBeta`](https://github.com/zaproxy/zap-extensions/tree/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/ascanrulesBeta/src/main/java/org/zaproxy/zap/extension/ascanrulesBeta)). Extra controls are brainproxy's documented [differences from ZAP](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/ACTIVE_RULES.md#differences-from-zap).

| Class | ZAP lines / code | Rust | Method in ZAP | Extra control in the Rust port |
|---|---|---|---|---|
| Reflected XSS | 1,086 / 878 | 530 | Send a harmless marker, find each HTML context, then send a payload for that context and require it back in the expected context; non-HTML responses get low confidence | — |
| SQLi error + boolean | 1,870 / 1,262 | 751 | See below | See below |
| SQLi time (MySQL, PostgreSQL, MSSQL) | 1,202 / 855 | 202 | Regression, see below | The whole high/low sequence must pass twice |
| SSTI | 492 / 298 | 181 | Error polyglot first; continue only if similarity to normal drops below 0.75; then arithmetic, with the result required between `zj` delimiters | — |
| Command injection (output) | 457 / 267 | 253 | `cat /etc/passwd` matched as `root:.:0:0`; `win.ini` matched as `[fonts]` | Resend with the command commented out; output must disappear |
| Command injection (time) | 330 / 201 | 130 | Same regression as SQLi | Must pass twice |
| Path traversal | 774 / 489 | 440 | `/etc/passwd` and `system.ini` content patterns; the weaker file-name check runs only if a non-existent name does not return a normal 200 page | — |
| Open redirect | 571 / 355 | 242 | Random host; parse `Location`, `Refresh`, meta tags and script, and compare the host exactly | Uses a random `.invalid` host, so no third party is named |
| CRLF | 195 / 122 | 77 | Seven payloads try to set a cookie with a random value; match it at the start of a response header line | — |
| SSRF | 207 / 151 | 57 | Needs an out-of-band service; skipped without one | An interaction raises the finding |
| CORS | 224 / 149 | 151 | Up to seven `Origin` values (random, `null`, prefix and suffix tricks); high risk if credentials are allowed | Reflection without credentials rated Low; one finding per host |

**SQL injection detail**
- Error-based: an error pattern counts only if it is absent from the original response and present after the attack. A bare HTTP 500 counts only if a safe value does not also give a 500, and then only at low confidence — [SqlInjectionScanRule.java](https://github.com/zaproxy/zap-extensions/blob/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/SqlInjectionScanRule.java)
- Boolean-based: refresh the original, require `AND 1=1` to match it fully and `AND 1=2` to differ; if both match, try `OR 1=1` — [same file](https://github.com/zaproxy/zap-extensions/blob/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/SqlInjectionScanRule.java)
- Comparison uses status code, HTML structure, headers, line count, word count, input reflections and error keywords, not raw text — [ComparableResponse.java](https://github.com/zaproxy/zap-extensions/blob/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/commonlib/src/main/java/org/zaproxy/addon/commonlib/http/ComparableResponse.java)
- The Rust port adds: repeat the comparison before reporting; `OR 1=2` must keep the original page; the error must return after a random value too; quotes doubled inside a value must remove the 500 — [ACTIVE_RULES.md](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/ACTIVE_RULES.md#differences-from-zap)

**Time-based detail**
- ZAP alternates a long delay (default 5 s) with a 1 s delay, up to 4 requests, and fits a line. It stops as soon as a response is faster than the requested delay. It reports only if correlation is above 0.85 and the slope is within 0.30 of 1.0 — [TimingUtils.java](https://github.com/zaproxy/zap-extensions/blob/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/commonlib/src/main/java/org/zaproxy/addon/commonlib/timing/TimingUtils.java), [MySQL rule](https://github.com/zaproxy/zap-extensions/blob/219e3b134373f7b8feb99983ce5da0ba843be252/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/SqlInjectionMySqlTimingScanRule.java)
- Caido uses one baseline, then a 10 s delay confirmed by a 15 s delay, each within 10% — [mysql-time-based](https://github.com/caido-community/scanner/blob/9cf89b767a2bb9bd1dfa4dc4a72eb53b29b9687c/packages/backend/src/checks/sql-injection/mysql-time-based/index.ts)

**General method (research)**
- PortSwigger's "Backslash Powered Scanning" compares pairs of probes (for example `'` against `\'`) by response attributes, sends each pair several times, shuffles the order, varies the probes slightly and adds cache busters — [PortSwigger Research](https://portswigger.net/research/backslash-powered-scanning-hunting-unknown-vulnerability-classes)

**Passive noise controls**
- The Rust port lowers or skips known noisy cases: `Access-Control-Allow-Origin: *` is rated Low, timestamps are grouped into one finding, source maps are skipped for error patterns, and card numbers without a nearby label get low confidence — [PASSIVE_RULES.md](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/PASSIVE_RULES.md)
- Secrets: count only provider-specific formats, or literals assigned to secret-like variable names, with placeholder filters — [secrets.rs](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/passive/rules/content/secrets.rs)

### Inferences
- **Suggested order:** (1) passive set, secrets and Retire.js data: no extra requests and the lowest risk; (2) CRLF, redirect, CORS, traversal and output-based command injection: short and near-deterministic; (3) SSTI, XSS with context, and error/boolean SQLi: these need the HTML context and response comparison helpers; (4) time-based checks, off by default because they are slow; (5) SSRF, only once an out-of-band listener exists.
- **Size range:** about 900 code lines for a BurpCraft-style active minimum (355 checks, 210 insertion points, 338 request context; counted), plus about 290 for its passive checks, about 7,600 for the robust version. The host already has a client, insertion points, scope and history, so the engine part should be smaller than in either project.
- **Shared controls matter more than payload count:** baseline comparison, a negative control request, one repeat before reporting, unique random markers and per-check request budgets recur in every robust implementation read here.
- Time-based checks should run one at a time per host, since parallel scan load distorts response times.
- A finding from a deterministic check could feed the existing LLM scan as evidence, and the LLM could choose which checks to run. This is a design idea, not something found in a source.

### Gaps
- No published false-positive or detection rates were found for these rules, so "reliable" here means documented controls, not measured accuracy. A test against a deliberately vulnerable local app is needed.
- It was not checked whether the host already has an out-of-band listener; SSRF and blind command injection depend on it.
- ZAP's XSS and SSTI helper classes (about 500 and 250 more code lines) are not included in the ZAP totals above.
