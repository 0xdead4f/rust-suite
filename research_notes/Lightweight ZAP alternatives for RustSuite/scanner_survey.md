# Lightweight open-source DAST scanners that could replace ZAP as a scan engine (state: 22 December 2026)

How to read this:
- **[P]** = I read it in a primary source: the project's repository, release metadata, licence file, documentation, or the paper itself.
- **[S]** = secondary source, or a search-result summary of a source I could not open.
- Release sizes are compressed download sizes from the GitHub releases API or PyPI, read on 2026-12-22, in MiB. No scanner was downloaded or run, so **installed sizes are not measured**.
- Star counts are from the GitHub API on 2026-12-22.

## Which candidates exist, and which can be ruled out quickly?

### Takeaway
Four tools fit the shape "take a recorded request, test its parameters, return machine-readable findings" with a permissive licence and no Java: **brainproxy**, **Vigolium**, **Nuclei `-dast`** and (XSS only) **Dalfox v3**. The first two are 2026 projects, were not on the original list, and have no independent detection evidence. Wapiti is the only maintained general scanner here with academic numbers, but it is Python, crawl-oriented and very weak on SQL injection in the most recent test.

### Cited Findings

**Found by searching, not on the original list**
- **brainproxy**: a Rust web-testing toolkit whose scan rules are ported from OWASP ZAP: 68 active rules, 60 ZAP-derived passive rules plus 9 of its own. It can also run Nuclei HTTP templates. [P] — [README](https://github.com/r4nd0mth1ngs/brainproxy)
- **Vigolium**: a Go scanner by the author of Jaeles, who calls it a "brand new scanner" that replaces Jaeles. It claims 337 modules (218 active, 119 passive). [P] — [Jaeles README](https://github.com/jaeles-project/jaeles), [Vigolium README](https://github.com/vigolium/vigolium)
- **Gulpsuite**: a Rust Burp-style desktop suite with its own active and passive scanner and a native Nuclei-template engine. [P] — [README](https://github.com/Aryma-f4/gulpsuite)
- **KageSec**: Python plus a Go engine, 61 modules (author's claim). [P] — [author's post](https://dev.to/zulhilmi_53f9b4ccb7861abc/i-built-an-open-source-dast-scanner-that-outfound-zap-4llo)
- **w4af**: a Python 3 port of w3af that describes itself as early alpha and supports only Ubuntu 22.04 with Python 3.11. [P] — [w4af README](https://github.com/w4af/w4af)
- **Yaklang**: an AGPL-3.0 security language and engine in Go. The Linux binary alone is 209 MB. [P] — [repo](https://github.com/yaklang/yaklang), [releases](https://github.com/yaklang/yaklang/releases)
- **Lonkero**: written in Rust, but its own page says "This software is proprietary". Not open source. [P] — [docs.rs page](https://docs.rs/crate/lonkero/latest)
- **Open Suite** (AGPL-3.0, 3,289 stars, created October 2026) is not an alternative: it embeds the ZAP engine and ships 255-478 MB downloads. [P] — [repo](https://github.com/open-web-security/open-suite)
- Narrow helpers: **commix** (command injection, GPL-3.0-or-later, v4.2 on 2026-12-20) and **SSTImap** (SSTI, GPL-3.0, v1.4 on 2026-08-25). **afrog** (MIT, about 30 MB, v3.5.12 on 2026-11-24) was looked up for metadata only. [P] — [commix](https://github.com/commixproject/commix), [SSTImap](https://github.com/vladko312/SSTImap), [afrog](https://github.com/zan8in/afrog)

**Quick exclusions**

| Tool | Why it falls out | Source |
|---|---|---|
| xray | "xray is not open source" (its own README). Last core scanner release 1.9.11, 2023-05-18 | [README](https://github.com/chaitin/xray/blob/master/README_EN.md), [releases](https://github.com/chaitin/xray/releases) |
| SCNR / "Codename SCNR" (now Spectre Scan) | Commercial product page with "Try or Buy" and an EULA | [Ecsypno](https://ecsypno.com/pages/codename-scnr) |
| Arachni | Repo archived; README says "Arachni has become obsolete". Licence forbids commercial use without written consent | [README](https://github.com/Arachni/arachni), [licence](https://github.com/Arachni/arachni/blob/master/LICENSE.md) |
| Jaeles | README: "archived and is no longer maintained". Last release 2023-07-08 | [README](https://github.com/jaeles-project/jaeles) |
| w3af | Last commit 2020-06-16; last release 2015-04-07 | [repo](https://github.com/andresriancho/w3af) |
| Vega | Java. Last push 2021-02-23 | [repo](https://github.com/subgraph/Vega) |
| Skipfish | Version 2.10b dates from 2012-12-04; the GitHub mirror was last pushed 2023-02-18 | [Ottawa thesis, table 4.1](https://ruor.uottawa.ca/bitstreams/11add7f9-dd00-4e35-bc44-ac1f68a2fc94/download), [mirror](https://github.com/spinkham/skipfish) |
| Nikto | Maintained, but it is a server and known-file checker, and its databases may not be redistributed outside the official Nikto package | [README](https://github.com/sullo/nikto) |
| Caido Scanner | MIT, but it is a plugin that runs inside Caido, not a standalone engine | [README](https://github.com/caido-community/scanner) |

### Inferences
- brainproxy is the closest architectural match: same language, a static CLI binary, an Apache-2.0 licence, and rule logic derived from the engine being replaced. It is also a competing intercepting proxy, so only its engine would be wanted.
- Gulpsuite is a weaker match: it is a GUI suite with bundled Chromium, and one review says it has no headless mode.

### Gaps
- GitHub search surfaced dozens of 2025-2026 "DAST scanner" repos with fewer than 10 stars. I did not evaluate them.

## For each: language, runtime, size, licence, activity, platforms and vulnerability classes?

### Takeaway
Dalfox v3 (about 6-7 MB) and brainproxy (30-44 MB CLI) are the only maintained options clearly lighter than ZAP Core (105 MB) that are single binaries. Nuclei is about 40-45 MB plus templates. Vigolium is 100-119 MB compressed, so it saves nothing on download size against ZAP Core, although it needs no Java.

### Cited Findings

Baseline: ZAP 2.17.1 is 105.3 MB for Core, 290.3 MB cross-platform and 269.8-274 MB for macOS. [P] — [ZAP releases](https://github.com/zaproxy/zaproxy/releases/latest)

**Main table** (all [P]; repository or release page linked in the first column)

| Tool | Language / runtime | Download size | Licence | Latest release | Platforms |
|---|---|---|---|---|---|
| [brainproxy](https://github.com/r4nd0mth1ngs/brainproxy/releases) | Rust, static binary | CLI: 37.5 MB Linux x64, 30.4 MB Linux arm64, 44 MB Windows x64. macOS arm64 only as a 16.8 MB GUI .dmg | Apache-2.0 | v0.11.1, 2026-12-15 (36 releases since 2026-10-18) | macOS arm64, Linux x64/arm64, Windows x64 |
| [Vigolium](https://github.com/vigolium/vigolium/releases) | Go, single binary | 100.4 MB macOS arm64, 115.5 MB Linux x64, 118.9 MB Windows x64 | MIT | v0.6.1, 2026-12-05 | macOS, Linux, Windows x64 |
| [Nuclei](https://github.com/projectdiscovery/nuclei/releases) | Go, single binary, plus a template repo | 41.6 MB macOS arm64, 44 MB Linux x64, 43.9 MB Windows x64 | MIT (engine and [templates](https://github.com/projectdiscovery/nuclei-templates)) | v3.11.1, 2026-08-08; templates v10.5.4, 2026-12-04 | macOS, Linux, Windows |
| [Dalfox](https://github.com/hahwul/dalfox/releases) | Rust (v3 rewrite), single binary | 6.1 MB macOS arm64, 6.8 MB Linux x64, 6.9 MB Windows x64 | MIT | v3.3.0, 2026-11-08 (v2.13.1 of 2026-11-23 is a backport of the old Go line) | macOS, Linux, Windows |
| [Wapiti](https://github.com/wapiti-scanner/wapiti) | Python 3.12-3.15 | 0.8 MB wheel, but it requires [Playwright](https://pypi.org/project/playwright/), whose wheel alone is 41-52 MB | GPL-2.0-or-later (source headers) | 3.3.8, 2026-12-18 | Linux, macOS; Windows see below |
| [sqlmap](https://pypi.org/project/sqlmap/) | Python | 8.5 MB wheel | GPL-2.0-or-later with its own clarifications | 1.10.12, 2026-12-03 | Anywhere Python runs |
| [Ghauri](https://github.com/r0oth3x49/ghauri) | Python 3 | repo about 0.4 MB | MIT | 1.4.3, 2025-10-04 (also its last push) | Anywhere Python runs |
| [Nikto](https://github.com/sullo/nikto) | Perl | repo about 6 MB | Code GPL-3.0; databases not GPL | 2.6.1, 2026-07-31 | Anywhere Perl runs |
| [Gulpsuite](https://github.com/Aryma-f4/gulpsuite/releases) | Rust, bundles Chromium | 114 MB macOS arm64 .dmg, 146 MB Linux, 353 MB Windows | MIT | v0.3.1, 2026-12-21 | macOS, Linux, Windows |
| [Caido Scanner](https://github.com/caido-community/scanner/releases) | TypeScript, needs Caido | 2 MB plugin | MIT | 1.1.0, 2026-12-05 | Where Caido runs |
| [Jaeles](https://github.com/jaeles-project/jaeles/releases) | Go | 9-18 MB | MIT | beta-v0.17.1, 2023-07-08 | Linux, macOS assets only |

**Maturity signals**
- brainproxy: created 2026-10-16, 24 stars, two human contributors (566 and 376 commits). Its core crate is not on crates.io. [P] — [repo](https://github.com/r4nd0mth1ngs/brainproxy)
- Vigolium: created 2026-03-08, 1,198 stars, effectively one developer (1,071 commits; the next contributor has 1). [P] — [repo](https://github.com/vigolium/vigolium)
- Vigolium embeds JavaScript-analysis helper binaries of about 100 MB (uncompressed). A `jstangle_stub` build tag replaces them with an empty stub; the docs present it as a developer shortcut, not a slim release. [P] — [HACKING.md](https://github.com/vigolium/vigolium/blob/main/HACKING.md)
- Wapiti on Windows: the README says it "can be accomplished through the use of WSL", while INSTALL.md lists native Windows virtual-environment commands. The two conflict. [P] — [README](https://github.com/wapiti-scanner/wapiti/blob/master/README.rst), [INSTALL](https://github.com/wapiti-scanner/wapiti/blob/master/INSTALL.md)

**Licence points that matter for an AGPL-3.0 host**
- sqlmap's licence says its authors treat as a derived work any application that "executes sqlmap and parses the results", or that aggregates it into a proprietary installer. [P] — [LICENSE](https://github.com/sqlmapproject/sqlmap/blob/master/LICENSE)
- Nikto's database files "may only be distributed as part of the official Nikto package or installer, for use exclusively with Nikto". [P] — [README](https://github.com/sullo/nikto)
- brainproxy's NOTICE lists the files ported from ZAP add-ons (Apache-2.0) and the bundled Retire.js data (Apache-2.0). [P] — [NOTICE](https://github.com/r4nd0mth1ngs/brainproxy/blob/HEAD/NOTICE)

**Vulnerability classes** (Y = a rule or module exists in the source or docs, which says nothing about how well it detects; N = none listed)

| Tool | SQLi | XSS | SSTI | Cmd inj. | Path trav. | SSRF | XXE | Redirect | CRLF | Passive headers/cookies |
|---|---|---|---|---|---|---|---|---|---|---|
| brainproxy | Y (error/boolean plus timing for 6 databases) | Y | Y | Y | Y | Y | Y | Y | Y | Y |
| Vigolium | Y (error, boolean, time, OOB) | Y | Y | Y (echo, timing, OOB) | Y | Y | Y | Y | Y | Y |
| Nuclei `-dast` | 2 templates | 2 general templates | 24 | 5 or so | 3 | 2 | 1 | 2 | 2 | Not in `-dast`; separate `-passive` mode |
| Wapiti | Y (error, boolean, time) | Y | N | Y | Y | Y (needs external endpoint) | Y | Y | Y | Y |
| Gulpsuite | Y | Y | Y | Y | Y | Y | Y | Y | Y | Y |
| Caido Scanner | MySQL error and time only | Y (reflected) | Y | Y | Y | N | Detects XML input only | Y | N | Y |
| sqlmap 1.10.x | Y | N | Y (`--ssti`) | Only through SQLi/SSTI takeover | N | N | Y (`--xxe`) | N | N | N |
| Dalfox | N | Y | N | N | N | N | N | N | N | N |
| Ghauri | Y | N | N | N | N | N | N | N | N | N |

Sources: [brainproxy rule files](https://github.com/r4nd0mth1ngs/brainproxy/tree/HEAD/crates/core/src/scan), [Vigolium modules](https://github.com/vigolium/vigolium/tree/main/pkg/modules), [Nuclei dast folder](https://github.com/projectdiscovery/nuclei-templates/tree/main/dast), [Wapiti README](https://github.com/wapiti-scanner/wapiti/blob/master/README.rst), [Gulpsuite rules](https://github.com/Aryma-f4/gulpsuite/blob/main/docs/vulnerability-classes.md), [Caido checks](https://github.com/caido-community/scanner/tree/main/packages/backend/src/checks), [sqlmap usage](https://github.com/sqlmapproject/sqlmap/wiki/Usage), [Dalfox README](https://github.com/hahwul/dalfox), [Ghauri README](https://github.com/r0oth3x49/ghauri). All [P].

- **Nuclei's DAST set is thinner than its headline count.** The `dast/` folder has 252 files, and 192 of them are XSS CSP-bypass variants. General coverage is one reflected-XSS template, one DOM-XSS template, one error-based SQLi template and one time-based SQLi template; there is no boolean-blind SQLi template. [P] — [dast folder](https://github.com/projectdiscovery/nuclei-templates/tree/main/dast)
- The error-based SQLi template sends three payloads (`'`, `"`, `;`) and matches database error strings. [P] — [template](https://github.com/projectdiscovery/nuclei-templates/blob/main/dast/vulnerabilities/sqli/sqli-error-based.yaml)
- sqlmap now also has `--nosql`, `--ldap`, `--xpath`, `--ssti`, `--xxe`, `--xslt` and `--graphql` switches. [P] — [usage wiki](https://github.com/sqlmapproject/sqlmap/wiki/Usage)

### Inferences
- Licence compatibility (my reading, not legal advice): MIT and Apache-2.0 code can be combined into an AGPL-3.0 app. "GPL-2.0-or-later" (Wapiti, sqlmap) can be taken under GPLv3, which is designed to combine with AGPLv3. Arachni's non-commercial clause is not OSI-style open source and conflicts with AGPL redistribution. Nikto's database term makes it unsuitable for bundling.
- Wapiti, sqlmap, Ghauri and Nikto all need an interpreter that Windows does not ship, so "bundled" means shipping a Python or Perl runtime too. Wapiti's Playwright dependency removes most of its size advantage.

### Gaps
- No installed (unpacked) sizes. Nuclei's template repository is large (GitHub reports about 829 MB including git history); I did not find the size of the release archive.
- I did not find a stand-alone macOS CLI asset for brainproxy v0.11.1.

## Can it take recorded raw requests, use an upstream proxy, limit rate and scope, and emit machine-readable output?

### Takeaway
Vigolium, Dalfox, sqlmap and Ghauri accept a raw HTTP request file directly. brainproxy accepts raw requests and HAR. Nuclei's current release does not take raw requests, but it does take Burp XML and Proxify JSONL/YAML. Wapiti has no request-file option.

### Cited Findings

| Tool | Recorded request input | Upstream proxy | Rate limit | Scope control | Output |
|---|---|---|---|---|---|
| brainproxy | `send request.http` records it, then `scan active --where ...`; `scan active --api recording.har` | HTTP CONNECT, SOCKS5 | `scan active --rate N` | Mandatory allow-list, checked at connect time | JSON envelope on every command, SARIF |
| Vigolium | `scan-request -i request.txt`; HAR and Burp XML via `-I` | `--proxy` | `--rate-limit`, `--max-per-host` | `scope.*` rules, Burp scope file | JSONL, HTML |
| Nuclei | `-im burp`, `jsonl`, `yaml`, `openapi`, `swagger` from a file; also a live `-dast-server` | `-proxy` HTTP/SOCKS5 | `-rl` (default 150/s) | `-fuzz-scope`, `-fuzz-out-scope` regex | JSONL, SARIF |
| Dalfox v3 | `-i raw-http`, `-i har`, auto-detected | `--proxy` HTTP/SOCKS | `--rate-limit` | `--include-url` regex | JSON, JSONL, SARIF |
| sqlmap | `-r` raw file, `-l` Burp or HAR log | `--proxy` | `--delay` only | `--scope` regex (with `-l`) | `--report-json` |
| Ghauri | `-r` raw file | `--proxy` | `--delay` only | Not found | Not found |
| Wapiti | None. URL, `--data`, `--swagger`, or `--mitm-port` (its own intercepting proxy instead of the crawler) | `-p` HTTP/SOCKS | `--tasks` concurrency only | `--scope url/page/folder/domain` | JSON, XML, CSV |
| Nikto | None (host or URL) | `-useproxy` | `-Pause` | Host-based | JSON, XML, CSV |

Sources, all [P]: [brainproxy README](https://github.com/r4nd0mth1ngs/brainproxy) and [manual](https://github.com/r4nd0mth1ngs/brainproxy/blob/HEAD/docs/MANUAL.md); [Vigolium README](https://github.com/vigolium/vigolium) and [cheat sheet](https://docs.vigolium.com/getting-started/cheat-sheet); [Nuclei README](https://github.com/projectdiscovery/nuclei) and [input formats](https://docs.projectdiscovery.io/tools/nuclei/input-formats); [Dalfox CLI](https://dalfox.hahwul.com/reference/cli/); [sqlmap usage](https://github.com/sqlmapproject/sqlmap/wiki/Usage); [Ghauri README](https://github.com/r0oth3x49/ghauri); [Wapiti manual](https://github.com/wapiti-scanner/wapiti/blob/master/doc/wapiti.ronn); [Nikto README](https://github.com/sullo/nikto).

- Nuclei: a raw-request input format was committed on 2026-07-31 and exists on the main branch, but the v3.11.1 tag (2026-08-08) does not contain it. [P] — [main branch](https://github.com/projectdiscovery/nuclei/tree/main/pkg/input/formats), [v3.11.1](https://github.com/projectdiscovery/nuclei/tree/v3.11.1/pkg/input/formats)
- Nuclei fuzzes query, path, header, cookie and body, with bodies parsed as JSON, XML or form data. [P] — [fuzzing docs source](https://github.com/projectdiscovery/docs/blob/main/templates/protocols/http/fuzzing-overview.mdx)
- Out-of-band callbacks: Nuclei uses public interactsh servers by default and has `-no-interactsh` and self-hosted options. Vigolium has OAST enabled by default. brainproxy uses its own local listener, which must be started. sqlmap asks first, and the default answer is no. [P] — [Nuclei README](https://github.com/projectdiscovery/nuclei), [Vigolium cheat sheet](https://docs.vigolium.com/getting-started/cheat-sheet), [brainproxy README](https://github.com/r4nd0mth1ngs/brainproxy), [sqlmap usage](https://github.com/sqlmapproject/sqlmap/wiki/Usage)

### Inferences
- Nuclei can be integrated today by writing recorded traffic as Proxify JSONL or Burp XML.
- Default public OAST servers would send target-related callbacks to a third party. A host tool should turn this off or make it opt-in.

### Gaps
- None of these behaviours was tested. They come from documentation and source only.

## What independent benchmark evidence exists?

### Takeaway
Independent, numeric evidence exists only for the older scanners: ZAP, Arachni, Wapiti, Skipfish and Vega. **I found no independent detection numbers for Nuclei `-dast`, Vigolium, brainproxy, Gulpsuite, Dalfox, Caido Scanner, sqlmap or Ghauri.** The evidence is enough to rule Wapiti out as a sole SQLi engine. It cannot rank the four best-fitting candidates.

### Cited Findings

**1. Reinforced WAVSEP, National College of Ireland MSc thesis (Sharma, 2025).** Author is a student; no stake seen. Default settings, full crawl, about 1,400 test cases. Tool versions are not stated in the parts I read. [P] — [thesis PDF](https://norma.ncirl.ie/9832/1/chetanyasharma.pdf)

Recall by class, as printed in tables 2-4:

| Class (tests) | ZAP | Arachni | Wapiti |
|---|---|---|---|
| Command injection (121) | 0.967 | 0.934 | 0.793 |
| Path traversal (941) | 0.119 | 1.0 | 0.573 |
| Redirect (69) | 1.0 | 1.0 | 0.667 |
| SQL injection (174) | 0.823 | **0.0** | **0.024** (4 found, 160 missed) |
| XSS (124) | 1.0 | 0.017 | 0.444 |
| Overall precision | 0.931 | 0.980 | 0.988 |
| Overall F1 | 0.548 | 0.880 | 0.681 |

- The thesis quotes the original Reinforced WAVSEP paper (Urbano, Perrone, Romano, 2022) with much higher F1 scores: ZAP 0.906, Arachni 0.986, Wapiti 0.904. It attributes the gap to tuned configurations and controlled URL sets. [S for the 2022 figures] — [thesis](https://norma.ncirl.ie/9832/1/chetanyasharma.pdf), [2022 paper](https://doi.org/10.1109/icecet55527.2022.9872956)

**2. OWASP Juice Shop, injection flaws only, Cardiff and Sheffield universities (Althunayyan et al., *Electronics*, 2022).** No external funding. Seven known SQLi, NoSQLi and SSTI flaws. [P] — [paper](https://eprints.whiterose.ac.uk/188856/1/electronics-11-02049-v2.pdf)
- ZAP 2.9.0 found 1 of 7 unaided and 2 of 7 when pages were visited through its proxy. Burp Suite Pro 2020.7 found at most 2 of 7.
- **Vega 1.0, Skipfish 2.10b and Wapiti 3.0.3 found 0 of 7.** No scanner reported a false positive.

**3. Gin & Juice Shop and DSVW, Lublin University of Technology (Kaźmierak, JCSI, 2025; received September 2024).** Polish text; tool versions not located. [P] — [paper](https://ph.pollub.pl/index.php/jcsi/article/download/6613/4834/31750)

| Target | Metric | ZAP | Wapiti | Skipfish |
|---|---|---|---|---|
| Gin & Juice Shop | Recall | 11.76% | **0%** | 11.76% |
| Gin & Juice Shop | Precision | 100% | 0% | 100% |
| DSVW | Recall | 37.5% | 37.5% | 33.33% |
| DSVW | Precision | 33.33% | 69.23% | 44.44% |

**4. WAVSEP and WackoPicko, University of Ottawa thesis (Khalil, 2018).** [P] — [thesis](https://ruor.uottawa.ca/bitstreams/11add7f9-dd00-4e35-bc44-ac1f68a2fc94/download)
- ZAP had the best overall WAVSEP detection, "a little under 80%", followed by Vega, Skipfish and Arachni. Arachni 1.5.1 found all SQLi and redirect cases. Wapiti 3.0.1 had "a poor detection rate on most vulnerability categories". Exact figures are only in charts.

**5. Papers with relevant tools whose result tables I could not open**
- Koman and Janiszewski (NASK, Poland), 2025: ZAP, Wapiti, w4af and SCNR on Juice Shop and VulnerableApp. The abstract says tools excel in different areas. [S] — [DOI](https://doi.org/10.1007/s10207-025-01054-8)
- Escarrone et al. (UNIPAMPA, Brazil), 2025: ten scanners with manual validation. A search summary of the full text lists Nuclei 3.2.9, Wapiti 3.1.8 and Nikto 2.5.0. [S] — [paper page](https://sol.sbc.org.br/index.php/sbseg_estendido/article/view/36791)
- Rosa et al. (UNIPAMPA), 2024: GoLismero, Nikto, Nuclei, OpenVAS, SecretScanner, Wapiti and ZAP on OWASP BWA and Juice Shop. [S] — [paper page](https://sol.sbc.org.br/index.php/errc/article/view/35458)
- Qadir et al., *PeerJ CS*, 2025: five free DAST tools on 75 real applications. The abstract calls ZAP the most effective DAST tool, measured by count and severity of findings, not against ground truth. [S, abstract] — [DOI](https://doi.org/10.7717/peerj-cs.2821)

**6. Tests run by parties with a stake (treat as marketing or self-assessment)**
- Pentest-Tools.com, February 2024, DVWA and Broken Crystals: Burp 29 of 39 on DVWA; ZAP reported 88 false SQL injections there. The publisher sells one of the tested scanners. No open-source tool other than ZAP was included. [P] — [PDF](https://pentest-tools.com/benchmarks/web-app-vulnerability-scanners-benchmark-2024.pdf)
- Escape, September 2025, Gin & Juice Shop: Escape 12 of 16, Qualys 9, ZAP 6, Intruder 3. Escape is the publisher. [P] — [post](https://escape.tech/blog/gin-juice-shop-benchmark-dast/)
- KageSec's author, June 2026 (year inferred from the profile date), Gin & Juice Shop: Nuclei returned 12 informational findings and no vulnerabilities, but it was only given the root URL. This does **not** test `-dast` on recorded requests. [P] — [post](https://dev.to/zulhilmi_53f9b4ccb7861abc/i-built-an-open-source-dast-scanner-that-outfound-zap-4llo)
- Dalfox v3.3.0 on XSSMaze v0.4.0, 2026-11-23: 1,018 of 1,040 (97.9%). XSSMaze comes from the same author as Dalfox. [P] — [score page](https://dalfox.hahwul.com/reference/xssmaze/)
- ZAP's own WAVSEP page shows 96% overall and warns that the results should not yet be relied on. [P] — [ZAP WAVSEP results](https://www.zaproxy.org/docs/scans/wavsep/)
- Vigolium publishes test definitions but no results. In its Juice Shop file, 17 of 19 cases are "soft" assertions, and in DVWA 8 of 12. [P] — [definitions](https://github.com/vigolium/vigolium/tree/main/test/benchmark/definitions), [benchmark doc](https://github.com/vigolium/vigolium/blob/main/docs/benchmark/benchmark-testing.md)
- A December 2026 review of Gulpsuite says it publishes no recall or false-positive data, so a clean report "proves little". [S] — [Starlog](https://starlog.is/articles/cybersecurity/aryma-f4-gulpsuite)

**7. Benchmarks that did not yield numbers**
- OWASP Benchmark: the project page (v1.2) lists no DAST scores. [P] — [OWASP Benchmark](https://owasp.org/www-project-benchmark/)
- Shay Chen's 2017 WAVSEP round tested ZAP 2.6.0, Arachni 1.5, IronWASP and WATOBO among open-source tools. Wapiti, w3af, Vega and Skipfish were not in that round. Most results are images; the text says a default ZAP install detected about 75% of SQLi cases. [P] — [blog post](http://sectooladdict.blogspot.com/2017/11/wavsep-2017-evaluating-dast-against.html)

### Inferences
- **Do not quote the thesis's overall F1 as a ranking.** Path traversal is 941 of 1,429 tests (66%), so it dominates the score. Arachni ranks first while finding no SQLi and 2 XSS. By my own unweighted average of the five recall values: ZAP 0.78, Arachni 0.59, Wapiti 0.50.
- Arachni's 0% on SQLi contradicts the 2018 thesis, where it found every SQLi case. That suggests a configuration or result-mapping problem in the 2025 study, which also lowers confidence in its Wapiti SQLi figure.
- Wapiti's weakness is still supported by three separate tests: 2.4% SQLi recall (2025), 0 of 7 on Juice Shop (2022), and 0% on Gin & Juice Shop (2025). Part of this is crawling failure, which matters less when requests are supplied. Its precision is consistently good.
- brainproxy's rules derive from ZAP's, so ZAP's per-class results are a plausible upper guide. A port can lose accuracy, and nobody has published a check.
- Recorded-request scanning removes the crawler from the equation, so every crawl-based figure above may understate what an engine does with good input.

### Gaps
- No vendor-neutral test of any tool in "recorded request" mode was found.
- The decisive missing evidence is a same-target run of brainproxy, Vigolium and Nuclei `-dast` against ZAP. ZAP's maintained WAVSEP fork has a Docker image and could serve ([announcement](https://www.zaproxy.org/blog/2025-09-08-zap-is-adopting-wavsep/)).

## Which are abandoned?

### Takeaway
Arachni, Jaeles, w3af, Vega, Skipfish and the xray 1.x scanner are dead or dormant. Ghauri has been quiet for 14 months. Everything else in the main table had a release in the second half of 2026.

### Cited Findings
- **Arachni**: repository archived; the last commit (2026-04-22) only fixed a README link. [P] — [repo](https://github.com/Arachni/arachni)
- **Jaeles**: declared unmaintained by its author, who points to Vigolium. [P] — [README](https://github.com/jaeles-project/jaeles)
- **w3af**: last commit 2020-06-16. The w4af fork was pushed 2026-10-21 but is alpha with 50 stars. [P] — [w3af](https://github.com/andresriancho/w3af), [w4af](https://github.com/w4af/w4af)
- **Vega**: last push 2021-02-23. [P] — [repo](https://github.com/subgraph/Vega)
- **Skipfish**: last version from 2012. [P] — [Ottawa thesis, table 4.1](https://ruor.uottawa.ca/bitstreams/11add7f9-dd00-4e35-bc44-ac1f68a2fc94/download)
- **xray**: last core release 2023-05-18; repository last pushed 2024-10-29. [P] — [releases](https://github.com/chaitin/xray/releases)
- **Ghauri**: last push and release 2025-10-04; not declared abandoned. [P] — [repo](https://github.com/r0oth3x49/ghauri)
- **Active**: Nuclei, Wapiti, sqlmap, Dalfox, Nikto, brainproxy, Vigolium, Gulpsuite and Caido Scanner all had repository pushes in December 2026. [P] — repositories linked above

### Inferences
- "Active" does not mean durable: Vigolium depends on one person, and brainproxy and Gulpsuite are about two months old.

### Gaps
- I did not check whether Arachni's old binary packages are still downloadable.
