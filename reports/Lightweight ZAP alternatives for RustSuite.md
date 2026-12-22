# Port ZAP's rules, not ZAP itself

**Build a small native scanner inside RustSuite, using about 30 selected checks ported from [brainproxy](https://github.com/r4nd0mth1ngs/brainproxy), and do not bundle an external engine.** brainproxy is an Apache-2.0 Rust proxy that has already translated 68 active and 60 passive ZAP rules, so RustSuite can take ZAP's detection logic without Java, a second process or a 100 MB download. The main risk is trust. brainproxy is two months old and has 24 stars, and its only detection results are its own. Port rule by rule, and ship a check only after it matches ZAP on the same recorded requests. If a check fails that test, connect to a ZAP the user has already installed instead of bundling one. Nuclei is worth adding later as an optional download for known CVEs, but it is not a substitute for ZAP's active scan. No scanner was run, built or measured for this report. Every detection figure comes from someone else's test.

## Four results would change this choice

| If this turns out to be true | Do this instead |
|---|---|
| Ported checks miss flaws that ZAP finds, or raise more false alarms | Connect to an installed ZAP over its API. The pre-cut backup still has an adapter (`engine/zap_engine.rs`, `zap_api.rs`, `zap_scanner.rs`, about 4,600 lines) |
| Users mainly want known-CVE and exposure checks | Offer Nuclei as an optional download, with its update check and public callback servers turned off (both are on by default). The backup has that integration too |
| Users want deep XSS testing only | Call [Dalfox](https://github.com/hahwul/dalfox/releases/tag/v3.3.0) as an optional external tool (about 6 MB, MIT) |
| Nobody will maintain about 7,600 lines of rules | Ship only the passive checks, and leave active testing to the AI scan and an installed ZAP |

## Only native rules keep the app small

RustSuite's macOS installer is 24.5 MB (the "23 MB" figure is the same file in MiB). All sizes below are decimal MB, for macOS arm64 unless noted.

| Option | Download cost | Licence | Maintenance | Fit as RustSuite's scanner |
|---|---|---|---|---|
| **Native rules, ported** | Rule data under 1 MB. Code growth is unmeasured; my guess is a few MB (brainproxy's [whole Windows installer](https://github.com/r4nd0mth1ngs/brainproxy/releases/tag/v0.11.1) is 14.4 MB) | Apache-2.0 source | You own it, with ZAP as the reference | **Best.** Uses RustSuite's own client, scope and history |
| Installed ZAP | 0 | Apache-2.0 | Active | Good fallback, but the user must install it |
| ZAP on demand | [110.4](https://api.github.com/repos/zaproxy/zaproxy/releases/latest) + [42.8 for Java](https://api.adoptium.net/v3/assets/latest/17/hotspot?vendor=eclipse) = 153 MB | Apache-2.0, plus bundled LGPL and other parts | Active | Works, but heavy |
| ZAP, slimmed and bundled | 130-132 MB (**estimate** from published file sizes, never built) | Same | You repackage each release | Poor: still over five times the installer |
| Nuclei `-dast` | [43.6 MB](https://github.com/projectdiscovery/nuclei/releases/tag/v3.11.1), about [130-135 MB installed](https://ghcr.io/v2/homebrew/core/nuclei/manifests/3.11.1) (Homebrew build; link needs a token) | MIT | Templates active; last engine release 8 August | Poor for custom-app flaws |
| [Vigolium](https://github.com/vigolium/vigolium) | About 105 MB | MIT | One developer, since March 2026 | No size gain, no published results |
| [Wapiti](https://github.com/wapiti-scanner/wapiti) | Under 1 MB, plus Python and Playwright | GPL-2.0; "or later" is [stated inconsistently](https://github.com/wapiti-scanner/wapiti/blob/master/pyproject.toml) | Active | Poor: cannot take a recorded request |

The full macOS ZAP package is 287 MB, and trimming it does not solve the problem. ZAP [refuses to start](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/java/org/zaproxy/zap/control/ControlOverrides.java) without its `network` add-on (26 MB), and its active rules pull in a [database add-on](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/oast/oast.gradle.kts) (23 MB). ZAP's own ["bare" Docker image](https://hub.docker.com/v2/repositories/zaproxy/zap-bare/tags) is still 392 MB compressed.

Nuclei looks lighter than it is useful. Its `dast/` folder has [252 templates](https://github.com/projectdiscovery/nuclei-templates/tree/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast), but 192 are browser-only variants of XSS that bypass a content security policy, and **only 55 run by default**. SQL injection testing in that default set is [three error-based payloads](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/sqli/sqli-error-based.yaml), with no boolean check. ZAP's equivalent rule uses [error, boolean, UNION and stacked-query techniques](https://github.com/zaproxy/zap-extensions/blob/main/addOns/ascanrules/src/main/javahelp/org/zaproxy/zap/extension/ascanrules/resources/help/contents/ascanrules.html).

## Embed the rule files behind one small adapter

Copy rule files and their helpers, not the `brainproxy-core` crate, which also brings [a second TLS stack, HTTP/3, SQLite and a JavaScript engine](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/Cargo.toml). The [13 core active rules](https://github.com/r4nd0mth1ngs/brainproxy/tree/178096b1a2a9921eb3df52295abaef57655dcf73/crates/core/src/scan/active/rules) call only about 15 methods on their scan context, such as "send this payload" and "report this". RustSuite's `HttpClient::send` and `HttpMessage::parameters` cover the core of that.

Three details need care. The rules are async, while RustSuite's client call blocks. Each probe must pass the scope check and be recorded in history, so that a finding can cite its request numbers. And findings are currently stored on the AI chat that raised them (`agent/chats.rs`), so scanner results need an owner of their own. Severity and confidence map one to one.

| Step | Checks | Why here |
|---|---|---|
| 1 | 16 passive rules, secrets, vulnerable JavaScript (about 3,100 lines) | Sends nothing, so it is the safest start |
| 2 | CRLF, open redirect, CORS, path traversal, command injection by output | Short, close to deterministic |
| 3 | Template injection, reflected XSS, error and boolean SQL injection | Needs the shared HTML-context and response-comparison helpers |
| 4 | Time-based SQL and command injection, off by default | Slow, and sensitive to network jitter |
| 5 | SSRF | Needs a callback listener, which RustSuite no longer has. The backup's `oast/` module (about 1,400 lines) could return as an opt-in |

Steps 2-5 are about 4,400 lines in brainproxy, including helpers. RustSuite should need less, because it already has the client, parameter parsing, scope and history.

## Check brainproxy before copying any code

**The project is young.** It was [created on 16 October 2026](https://api.github.com/repos/r4nd0mth1ngs/brainproxy) and has two human contributors. Its docs say the initial ports were [written by coding agents from specs extracted from ZAP's Java](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/RULE_UPDATES.md). Treat it as a useful draft, and pin commit `178096b`.

**Attribution is incomplete.** Its [NOTICE](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/NOTICE) omits several ZAP add-ons that its own [active](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/ACTIVE_RULES.md) and [passive](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/PASSIVE_RULES.md) rule lists credit (`ascanrulesAlpha`, `pscanrulesBeta`, `pscanrulesAlpha`, `soap`). Take the origin from the header of each rule file, credit both ZAP and brainproxy in RustSuite's `NOTICE.md`, and mark changed files, as Apache-2.0 requires. Apache-2.0 code [can be included in GPLv3 projects](https://www.apache.org/licenses/GPL-compatibility.html), and I read AGPL-3.0 the same way. This is not legal advice.

**The rules deliberately differ from ZAP.** The [documented changes](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/ACTIVE_RULES.md#differences-from-zap) mostly cut false alarms, but some cost coverage. Path traversal reads `/proc/version` instead of `/etc/passwd`, which is safer but finds BSD and macOS servers only through directory listings. Smaller differences appear only in code comments. Compare each rule with its Java original. An [open drift issue](https://github.com/r4nd0mth1ngs/brainproxy/issues/158) also lists upstream ZAP changes not yet ported, including false-positive fixes in passive rules.

**The tests will not transfer as they are.** I found tests for CRLF, CORS, SSRF, redirect, template injection and SQL injection, but they run through brainproxy's own scan harness or command line. Each ported rule needs one vulnerable and one safe local test page.

**The deciding test is a side-by-side run.** Send the same recorded requests through ZAP 2.17.1 and the ported rules, on OWASP Benchmark and on [ZAP's maintained WAVSEP](https://www.zaproxy.org/blog/2025-09-08-zap-is-adopting-wavsep/). My suggested bar: a class ships only if it finds at least as many real flaws as ZAP, with no more false alarms. WAVSEP matters because brainproxy was tuned on OWASP Benchmark.

## The evidence favours ZAP's logic, weakly

| Test | Result | Weight |
|---|---|---|
| [Linköping thesis, 2024](https://liu.diva-portal.org/smash/get/diva2:1868722/FULLTEXT01.pdf), OWASP Benchmark | Recall: ZAP 0.49, Wapiti 0.47, Nuclei `-dast` 0.0 | Independent, but Nuclei had only 21 such templates then |
| [DASTestBed, 2026](http://www.isdfs.org/2026/wp-content/uploads/2026/03/ISDFS2026-Program_and_ABSTRACT_Book-19.03.pdf), DVWA | ZAP recall 0.97, precision 0.70. Nuclei 0.15 and 1.00 | Abstract only; no versions or Nuclei mode given |
| [Flask app preprint, 2026](https://zenodo.org/records/23359901) | ZAP 7 of 12 flaws, Nuclei 3 | Very small |
| [NCI student project, 2025](https://norma.ncirl.ie/9832/1/chetanyasharma.pdf), WAVSEP | SQL injection recall: ZAP 0.82, Wapiti 0.02 | Weak: no versions found, and Arachni implausibly scored 0 |
| [brainproxy 0.9.0 notes](https://github.com/r4nd0mth1ngs/brainproxy/releases/tag/v0.9.0), OWASP Benchmark | Score 52.2% in 0.8.4, then 95.5%, with no false positives | **Interested party**, not reproduced |

brainproxy's score needs careful reading. The run used `--inject-names`, which is [off by default at that strength](https://github.com/r4nd0mth1ngs/brainproxy/blob/178096b1a2a9921eb3df52295abaef57655dcf73/docs/MANUAL.md), and the same benchmark guided the improvements. The older 0.8.4 numbers are more informative: 75.6% on XSS and 16.5% on path traversal, against [75.6% and 15.0% for ZAP 2.13.0](https://arxiv.org/pdf/2501.05907) in a separate study. That suggests a faithful port in those two classes, but it is not proof: SQL and command injection scored well above that study's ZAP. ZAP's low path traversal score also means that matching ZAP is a floor, not a goal.

None of these sources reports a test on recorded requests, which is how RustSuite would scan.

**Where the research notes disagreed, I went back to the sources:**

| Point | Conflict | Used here |
|---|---|---|
| ZAP Core size | 105 or 110 MB | Same file: 110,391,440 bytes, which is 110.4 MB or 105.3 MiB |
| Independent Nuclei `-dast` result | Two notes said none exists | One does: the Linköping appendix shows the `-dast` flag |
| brainproxy results | Notes said none published | Self-published scores exist, as above; no independent ones found |
| Nuclei templates | 252, 192 or 55 | All correct. I recounted the first two; 55 is the notes' count of what runs by default |
| Wapiti on SQL injection | Recall 0.56 or 0.02 | Different benchmarks, left unresolved. Wapiti is ruled out on fit, not on this |

## Conclusion

ZAP's size comes from Java, add-ons and browser automation, while the part RustSuite lacks is a few thousand lines of careful request-and-compare logic. That logic is openly licensed and already drafted in Rust, so the real cost is verification, not code.

Start with step 1 and one step 2 rule, such as CRLF, as a trial. That exercises the adapter, the findings storage and the attribution process before any larger commitment, and the passive checks stay useful even if the active port is abandoned.
