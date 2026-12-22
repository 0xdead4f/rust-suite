# Nuclei as an embedded active/passive scan engine (in place of ZAP)

State as of 2026-12-22. Engine facts come from reading source at tag **v3.11.1** (latest release, 2026-08-08) and, where marked "dev", the unreleased `dev` branch at commit `4c6816b`. Template facts come from `nuclei-templates` `main` at commit `fe742fa` (2026-12-22). Nothing was run: behaviour described as "verified" means **verified by reading source, templates, API metadata or maintainers' replies**, not by execution.

**Bottom line for the writer**
- Nuclei v3.11.1 is a CVE/exposure template runner with a thin generic DAST layer. It is not a like-for-like ZAP active-scan replacement.
- Of 252 `dast/` templates, only **55** run by default without a headless browser. SQLi in that default set is **error-based with three payloads**.
- Three defaults silently cut coverage: the ignore list, a 10-miss-per-parameter cap, and JSON number/boolean fields that cannot take string payloads.
- `dev` is 1,360 commits ahead of the last release and holds many DAST fixes that no released binary contains.

## 1. What do the dast/ templates cover per class, and what does ZAP do that Nuclei does not?

### Takeaway
The file count misleads in both directions: 192 of the 194 XSS files are single-payload CSP-bypass gadgets that need a browser, while the few SQLi/LFI/redirect files carry dozens of payloads. Boolean-based and UNION SQLi, stored XSS and reliable time-based detection are absent from Nuclei's default DAST set and present in ZAP's release rules.

### Cited Findings

**Counts (verify the brief's numbers)**
- 14,901 `.yaml` files in the repo: http 12,442; cloud 671; file 448; network 333; code 306; **dast 252**; workflows 207; javascript 143; the rest small. Total about 38.0 MB of YAML; `dast/` is about 0.39 MB. The brief's figures are confirmed. — [nuclei-templates @ fe742fa](https://github.com/projectdiscovery/nuclei-templates/tree/fe742faafdd348e7b071e5736aaf9a2db5172c93)
- `dast/vulnerabilities`: xss 194 (192 in `csp-bypass/`), ssti 24 (19 out-of-band), injection 5, cmdi 3, lfi 3, sqli 2, ssrf 2, redirect 2, crlf 2, csti 1, rfi 1, xxe 1. Plus `dast/cves` 8 and `dast/ai` 4. — [dast tree](https://github.com/projectdiscovery/nuclei-templates/tree/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast)
- 194 of the 252 contain a `headless:` block (192 CSP bypasses, DOM XSS, Angular CSTI). Headless templates are not loaded without `-headless`. — [capability.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/templates/capability.go)
- A further 3 are dropped by the default ignore list: `time-based-sqli.yaml` is listed by path, and `unix-command-injection.yaml` / `windows-command-injection.yaml` carry the ignored tag `fuzz`. The list's own comment says listed files "have weak matchers and may generate FP results". — [.nuclei-ignore](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/.nuclei-ignore)
- Net: **252 − 194 − 3 = 55 templates** run with plain `-dast`; 31 of those 55 contain an interactsh payload (own count over the tree above).

**Per class**

| Class | Payloads and detection (Nuclei) | Fuzzed positions |
|---|---|---|
| SQLi error-based | 3 payloads appended: `'`, `"`, `;`. Large DBMS error-regex list (MySQL, PostgreSQL, MSSQL, Oracle, DB2, Informix and many others). No baseline comparison. [sqli-error-based](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/sqli/sqli-error-based.yaml) | whole request (body, query, header, path, cookie) |
| SQLi time-based | 76 payloads (MySQL, MSSQL, PostgreSQL; no Oracle or SQLite), all 7 s sleeps. Match is just `duration>=7 && duration<=16` after one baseline GET. **Ignored by default.** [time-based-sqli](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/sqli/time-based-sqli.yaml) | query, body |
| SQLi boolean / UNION / stacked | **None** | – |
| Command injection, OAST | 4 polyglots using nslookup/ping/wget; needs a DNS/HTTP callback. [blind-oast-polyglots](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/cmdi/blind-oast-polyglots.yaml) | query, body |
| Command injection, in-band + time | Unix: 15 payloads (`;id`, `cat /etc/passwd`, `sleep 5`); Windows: 14. Output regex or `duration >= 4`, no baseline. GET only. **Ignored by default.** [unix](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/injection/unix-command-injection.yaml), [windows](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/injection/windows-command-injection.yaml) | query only |
| Code injection | Python: 10 `eval`/`__import__` payloads matching `root:.*:0:0:`; Ruby `open` pipe via OAST. [python](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/cmdi/python-code-injection.yaml), [ruby](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/cmdi/ruby-open-rce.yaml) | query, body |
| LFI | Linux: about 47 payloads in low/medium/high tiers (10 at the default "low"); Windows: 38 (8 at low). Both use `mode: multiple`, replacing **every** parameter at once. `lfi-keyed`: 25 payloads, one parameter at a time, only on 30 listed parameter names or path-like values. Matches passwd, win.ini, web.config and web.xml content. [linux](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/lfi/linux-lfi-fuzz.yaml), [windows](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/lfi/windows-lfi-fuzz.yaml), [keyed](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/lfi/lfi-keyed.yaml) | query, body |
| SSRF | Full-response: 16 payloads (interactsh page, `file://`, AWS/Alibaba/Tencent/DigitalOcean metadata, localhost SSH/MySQL/Redis) on 30 parameter names or URL-valued parameters. Blind: 5 OAST payloads, only where the value looks like a URL or path; needs an HTTP callback (a DNS-only hit does not count). [response-ssrf](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/ssrf/response-ssrf.yaml), [blind-ssrf](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/ssrf/blind-ssrf.yaml) | query, body |
| XSS | Reflected: **1 payload**, `'"><NNNNN>` reflected unencoded in `text/html`. DOM: 1 `alert()` payload in a real browser. CSP bypass: 192 files, each fires only if the CSP header names a given host. No stored XSS. [reflected-xss](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/xss/reflected-xss.yaml), [dom-xss](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/xss/dom-xss.yaml), [CSP example](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/xss/csp-bypass/youtube-suggestqueries-csp-bypass.yaml) | body, query, path (reflected) |
| SSTI | 14 arithmetic probes (its reference list links ZAP's SSTI rule), 4 engine-specific in-band, 19 engine-specific OAST. The best-covered class. [reflection-ssti](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/ssti/reflection-ssti.yaml) | query, body |
| XXE | 3 payloads (win.ini, passwd, OAST), only where a parameter name contains `xml` or the value already looks like XML; plus a 2-payload XInclude template. [generic-xxe](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/xxe/generic-xxe.yaml), [xinclude](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/injection/xinclude-injection.yaml) | query, body |
| Open redirect | 1 payload plus about 106 bypass payloads on a long parameter-name list; matches the `Location` header with 301/302/307. [open-redirect](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/redirect/open-redirect.yaml), [bypass](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/redirect/open-redirect-bypass.yaml) | query, body |
| CRLF | 41 escape variants (10 at the default "low") injecting a `Set-Cookie`. [crlf-injection](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/crlf/crlf-injection.yaml) | query, body |

- Only two shipped templates (`sqli-error-based`, `xpath-error-based`) ever fuzz headers or cookies (`part: request`), and only three name `part: path`. No `dast/` template mentions PATCH or DELETE. (own grep over the tree) — [dast tree](https://github.com/projectdiscovery/nuclei-templates/tree/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast)

**Engine defaults that cut coverage**
- **10-miss cap.** Each non-matching response marks a parameter as "uninteresting"; after `-fuzz-param-frequency` marks (default 10) it is skipped. The key is host + template + parameter name, with **no URL path**. — [tracker.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/frequency/tracker.go), [parts.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/parts.go), [request_fuzz.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/protocols/http/request_fuzz.go)
- A user reported that `response-ssrf` sends only its first 10 payloads, so the cloud-metadata and localhost probes were skipped. A maintainer confirmed this is the frequency limit and pointed to raising the flag (Sept 2024). The same code is in v3.11.1 and dev. — [issue #5561](https://github.com/projectdiscovery/nuclei/issues/5561)
- `-fuzz-aggression` defaults to `low`. — [main.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/cmd/nuclei/main.go)
- The engine contains a `time_delay` analyzer (repeated requests, correlation and slope checks) and an XSS context analyzer, but **no template under `dast/` references any analyzer** (0 grep hits). — [time analyzer](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/analyzers/time/analyzer.go), [dast tree](https://github.com/projectdiscovery/nuclei-templates/tree/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast)

**ZAP release-status rules for the same classes** (all from [ZAP ascanrules help](https://github.com/zaproxy/zap-extensions/blob/main/addOns/ascanrules/src/main/javahelp/org/zaproxy/zap/extension/ascanrules/resources/help/contents/ascanrules.html) unless noted)
- SQLi rule 40018 uses "error based, boolean based, Union based, and stacked query" techniques on URL and form parameters. In source, MEDIUM strength allows up to 8 error, 6 boolean and 5 UNION requests per parameter; boolean checks compare pairs such as `AND 1=1` / `AND 1=2`. — [SqlInjectionScanRule.java](https://github.com/zaproxy/zap-extensions/blob/main/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/SqlInjectionScanRule.java)
- Separate time-based SQLi rules for Hypersonic, MsSQL, MySQL, Oracle and PostgreSQL. The MySQL rule verifies through `TimingUtils.checkTimingDependence` with error ranges 0.15 and 0.30, the same constants as Nuclei's unused analyzer. — [SqlInjectionMySqlTimingScanRule.java](https://github.com/zaproxy/zap-extensions/blob/main/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/SqlInjectionMySqlTimingScanRule.java)
- In-band and time-based command injection as two rules; context-aware reflected XSS (attribute, URL, comment, etc.); **stored XSS**; path traversal including a filename check; PHP/ASP code injection; SSI; XSLT; XPath; padding oracle; parameter tampering; buffer overflow; format string; blind SSTI and XXE via the OAST add-on.
- ZAP's default injectable targets are query string, POST data and plain body, with multipart, XML, JSON, GWT, OData and DWR handlers on. Cookies, headers and URL path are off by default. — [ScannerParam.java](https://github.com/zaproxy/zaproxy/blob/main/zap/src/main/java/org/parosproxy/paros/core/scanner/ScannerParam.java)
- The release rule list contains no generic SSRF rule (only "Cloud Metadata Attack" against misconfigured NGINX via the Host header).

**Unreleased (dev only)**
- PR #7546 (merged 2026-12-01) adds engine analyzers for SQLi, command injection, SSRF, LFI, SSTI, CORS, CRLF, redirect and host header, with baseline comparison. — [PR #7546](https://github.com/projectdiscovery/nuclei/pull/7546)
- The new SQLi analyzer is still error-based only (8 breaking tokens); command injection looks for `id` output only; SSRF is in-band AWS/GCP metadata only. — [dev analyzers](https://github.com/projectdiscovery/nuclei/tree/dev/pkg/fuzz/analyzers)

### Inferences
- For generic injection testing of a custom app, default Nuclei is clearly weaker than default ZAP on SQLi (no boolean/UNION, time-based off), in-band command injection (off, GET-only) and XSS (one probe, no context analysis, no stored).
- Nuclei is comparable or better on SSTI engine variety, SSRF, open-redirect payload variety and known-CVE checks, which ZAP does not try to match.
- The frequency key has no path, so on a REST API a parameter called `id` stops being tested for a template after 10 misses anywhere on that host. With `sqli-error-based` (3 payloads) that is about four endpoints. A host should pass a very high `-fuzz-param-frequency`.
- `mode: multiple` in the main LFI templates replaces every parameter together, so requests that need another valid value (a token, a record ID) will probably fail before reaching the vulnerable code.
- Filling the gaps means writing and maintaining a private template pack: boolean SQLi needs a multi-request comparison that is awkward in this engine, and v3.10.0 explicitly rejects request-conditions in fuzzing ([PR #7466](https://github.com/projectdiscovery/nuclei/pull/7466)).

### Gaps
- No measured request counts per scanned request; not derivable without a run.
- Whether the new analyzers will be wired into templates or enabled by default at the next release is not stated in the PR.
- ZAP beta/alpha rules were not reviewed.

## 2. What benchmark or practitioner evidence exists on detection and false-positive rates?

### Takeaway
I found **no independent benchmark of Nuclei's `-dast` mode** giving detection or false-positive rates against ZAP or Burp. The evidence is one self-interested blog test, one academic paper whose numbers I could not read, and individual tracker reports.

### Cited Findings
- A dev.to post tests against ginandjuice.shop: ZAP 7 findings (4 high, 3 medium) in about 25 min; standalone Nuclei 12 findings, **all informational**, in 6 min, root URL only; the author's own tool 21. The author builds that competing scanner, gives no false-positive counts and does not list the Nuclei flags. — [dev.to](https://dev.to/zulhilmi_53f9b4ccb7861abc/i-built-an-open-source-dast-scanner-that-outfound-zap-4llo)
- A 2024 Brazilian regional-conference paper (Rosa et al., ERRC 2024) covers GoLismero, Nikto, **Nuclei**, OpenVAS, SecretScanner, Wapiti and **ZAP** on OWASP BWA and Juice Shop. Its abstract concludes that combining tools is essential. Per-tool numbers were not accessible. — [SBC](https://sol.sbc.org.br/index.php/errc/article/download/35458/35245)
- False-positive reports against `dast/` templates: `time-based-sqli` flagged in 2 seconds (June 2024), [#10129](https://github.com/projectdiscovery/nuclei-templates/issues/10129); `xinclude-injection` matching ordinary JavaScript because `root:.*?:[0-9]*:[0-9]*:` is too loose (Jan 2026), [#14775](https://github.com/projectdiscovery/nuclei-templates/issues/14775).
- False-negative report: both open-redirect templates miss a redirect behind a substring allowlist, reported with v3.11.1 (Nov 2026). — [#17744](https://github.com/projectdiscovery/nuclei-templates/issues/17744)
- Per the search summary only (not opened): Pentest-Tools' 2024 vendor benchmark covers ZAP and Burp but not Nuclei, and reports many ZAP SQLi false positives on DVWA. — [Pentest-Tools PDF](https://pentest-tools.com/benchmarks/web-app-vulnerability-scanners-benchmark-2024.pdf)

### Inferences
- The same loose `root:.*?:` pattern is still in `lfi-keyed`, `response-ssrf` and `generic-xxe`, so similar false positives on minified JavaScript are likely there.
- `sqli-error-based` does no baseline check, so a page that already contains a DBMS error string will be reported.
- A small in-house bake-off (same recorded requests through ZAP and Nuclei against a known-vulnerable app) is the only way to get numbers fit for a decision.

### Gaps
- No Burp-versus-Nuclei-DAST data of any quality found.
- The ERRC paper's tables and its Nuclei flags could not be read.

## 3. Do the input modes work with recorded requests (cookies, JSON, multipart, GraphQL)?

### Takeaway
Yes in principle: each input mode carries a full raw request, including cookies and body. But v3.11.1's raw parser and body encoders are fragile, and several fixes exist only on `dev`. A host must normalise requests before handing them over.

### Cited Findings

**Input modes in v3.11.1**
- `-im` accepts list, burp, jsonl, yaml, openapi, swagger; any value other than `list` implies `-dast`. — [docs](https://docs.projectdiscovery.io/opensource/nuclei/running), [runner.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/runner/runner.go)
- `-im jsonl` is the Proxify shape. Only `url` (or `request.endpoint`) and `request.raw` are used; bad lines are warned about and skipped. Minimal line: `{"url":"https://h/p?a=1","request":{"raw":"POST /p?a=1 HTTP/1.1\r\nHost: h\r\n..."}}`. — [json.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/input/formats/json/json.go)
- `-im burp` reads Burp XML with base64 requests but returns an error at the **first** unparsable item. Fixed on dev 2026-12-07. — [burp.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/input/formats/burp/burp.go), [#8434](https://github.com/projectdiscovery/nuclei/issues/8434)
- `-im openapi` synthesises requests from the schema (JSON, XML, form, multipart, text). Security schemes, links and callbacks are not handled, so it does not use recorded sessions. — [formats README](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/input/formats/README.md)
- `-dast-server` listens on `localhost:9055`: `POST /fuzz` with `{"raw_http","url"}`, plus `GET /stats` and `/stats.json`. — [server.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/server.go)

**Body formats and positions**
- Engine components: body, query, header, path, cookie. Body formats: JSON, XML, form, multipart, raw. — [component.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/component/component.go), [dataformat.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/dataformat/dataformat.go), [docs](https://docs.projectdiscovery.io/templates/protocols/http/fuzzing-overview)
- About 70 headers are never fuzzed, including Authorization, Cookie (as a header), Host, Forwarded, Accept-Language and X-Requested-With. — [headers.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/component/headers.go)
- **JSON numbers and booleans are not injectable with string payloads.** `SetParsedValue` parses the payload as an integer or boolean, fails, and the parameter is silently skipped. `{"id": 5}` therefore gets no SQLi test. Still true on dev, and described in open issue #8901. — [value.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/component/value.go), [#8901](https://github.com/projectdiscovery/nuclei/issues/8901)
- JSON bodies must be objects: the source comment says "For now JSON only supports objects as the root data type and not arrays". For array values, only the last element is replaced. — [json.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/dataformat/json.go), [value.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/component/value.go)
- Multipart: text fields and file contents are fuzzed; filename and part content type are kept as metadata, not fuzzed. — [multipart.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/fuzz/dataformat/multipart.go)
- GraphQL has no specific support in v3.11.1 (it is treated as a plain JSON object). Variables and inline-argument fuzzing merged to dev on 2026-10-09. — [PR #7588](https://github.com/projectdiscovery/nuclei/pull/7588)
- XML/SOAP: open bug filed 2026-12-22. Rebuilding strips namespace prefixes and reorders elements; the reporter saw 36 of 36 SOAP requests sent with a broken envelope. — [#9101](https://github.com/projectdiscovery/nuclei/issues/9101)

**Known bugs.** Issues are mostly reported against dev builds. "Confirmed" means I found the faulty code in the v3.11.1 source; "reported on dev" means I did not check whether v3.11.1 has it. All are fixed only on dev unless noted.
- Confirmed: raw parser takes line 2 as the Host line and **panics on a header with an empty value** (`X-Empty:`), ending the whole scan. Affects burp, jsonl, yaml and openapi. Closed 2026-08-11, three days after v3.11.1; the faulty code is present in the v3.11.1 source. — [#7626](https://github.com/projectdiscovery/nuclei/issues/7626), [http.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/input/types/http.go)
- Confirmed: only the last of several `Cookie:` header lines is kept. — [#8464](https://github.com/projectdiscovery/nuclei/issues/8464)
- Reported on dev: cookie fuzzing alters payloads with quotes, semicolons or spaces. — [#8368](https://github.com/projectdiscovery/nuclei/issues/8368)
- Confirmed: JSON numbers can be rounded or reformatted (decoded as floats). — [#8348](https://github.com/projectdiscovery/nuclei/issues/8348)
- Confirmed: multipart field order is randomised, and repeated file fields take the first file's name and type. — [#8624](https://github.com/projectdiscovery/nuclei/issues/8624)
- Confirmed: trailing and double slashes dropped on path fuzzing, multi-value headers duplicated, array payloads leaking back into the original request. — [#8625](https://github.com/projectdiscovery/nuclei/issues/8625)
- Reported on dev: rebuilt XML loses entity escaping. — [#8756](https://github.com/projectdiscovery/nuclei/issues/8756)
- Reported on a dev build labelled v3.11.1: request data captured in a template variable and containing `{{...}}` is evaluated as template DSL and sent to the target. — [#8054](https://github.com/projectdiscovery/nuclei/issues/8054)
- Still open on dev: plain-text bodies parsed as forms ([#8901](https://github.com/projectdiscovery/nuclei/issues/8901)); path fuzzing drops reserved characters ([#8346](https://github.com/projectdiscovery/nuclei/issues/8346)).

**`-dast-server` specifics (v3.11.1 source)**
- `/fuzz` returns an empty 200 with no job ID; there is no per-job status, results or cancel endpoint. Progress is only aggregate (`endpoints_in_queue`, `endpoints_being_tested`). — [server.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/server.go)
- One worker by default (`FUZZ_MAX_WORKERS`), queue of 10,000 (`FUZZ_BUFFER_SIZE`). — [server.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/server.go)
- Requests are de-duplicated for the process lifetime, **ignoring Cookie and Authorization**. — [dedupe.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/dedupe.go)
- The token is optional, at least 16 characters, and passed in the URL query. Responses carry `Access-Control-Allow-Origin: *`. — [server.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/server.go), [options.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/runner/options.go)
- Dev adds `-dast-proxy` (an intercepting proxy feeding the queue), `-im har`, `-im http` and Katana input. — [PR #7725](https://github.com/projectdiscovery/nuclei/pull/7725), [#8003](https://github.com/projectdiscovery/nuclei/pull/8003), [#7629](https://github.com/projectdiscovery/nuclei/pull/7629), [#7545](https://github.com/projectdiscovery/nuclei/pull/7545)

### Inferences
- `-im jsonl` in short-lived processes is the best fit: simple to generate, tolerant of bad lines, clear end-of-scan (process exit), and cancel means killing the process.
- Pre-processing the host needs for v3.11.1: emit HTTP/1.1; put `Host` on line 2; drop or fill empty-value headers; join multiple `Cookie` lines (HTTP/2 clients may split them); avoid bodies ending in a newline that matters, since one trailing newline is trimmed.
- In server mode, retesting the same request after a fix, or as another user, is dropped as a duplicate until restart. Without a token, any web page open in the user's browser could probably queue scans on port 9055 (simple cross-origin POST, no content-type check). Always set a token.
- Server mode returns before the ignore list is read, so it probably does load `time-based-sqli` and the `fuzz`-tagged command-injection templates that the CLI path drops.
- Results carry no caller-supplied ID. Correlate by running one process per request, or by adding a unique marker header to each raw request and reading it back from the `request` field.

### Gaps
- None of these paths was exercised; server-mode ignore-list behaviour and the cross-origin risk come from source reading only.
- HTTP/2-only and WebSocket targets were not examined.

## 4. Operation: output, proxy, rate limits, scope, passive, OAST, telemetry, updates, resources

### Takeaway
It drives cleanly as a child process with JSONL output, but three outbound channels are **on by default**: update/template downloads (which send a hashed machine ID) and third-party interactsh servers. Cloud upload is off by default. `-passive` is not a ZAP-passive substitute.

### Cited Findings

**Output and control** (flags from [main.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/cmd/nuclei/main.go))
- `-jsonl` writes one finding per line. Fields include `template-id`, `info`, `matcher-name`, `matched-at`, `request`, `response`, `curl-command`, `interaction`, and for DAST `is_fuzzing_result`, `fuzzing_method`, `fuzzing_parameter`, `fuzzing_position`. — [output.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/output/output.go)
- `-omit-template` drops the base64 template; `-omit-raw` drops request/response; `-silent` shows findings only; `-stats-json` gives progress.
- Rate and concurrency defaults: `-rl` 150 req/s, `-c` 25 templates, `-bs` 25 hosts, `-pc` 25 payloads, `-timeout` 10 s, `-mhe` 30 host errors. Server mode drops `-c` and `-bs` to 1. — [server.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/server.go)
- `-proxy` takes HTTP or SOCKS5. Nuclei checks the proxy is alive at startup and **fails if it is not**. Its own internal traffic bypasses the proxy unless `-proxy-internal` is set. — [proxy.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/runner/proxy.go)
- `-fuzz-scope` / `-fuzz-out-scope` are regexes matched against the full URL; out-of-scope wins; no rule means everything is in scope. — [scope.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/server/scope/scope.go)

**Passive mode**
- `-passive` runs HTTP templates over stored responses. Docs: "Passive mode support is limited for templates having {{BasedURL}} or {{BasedURL/}} as base path." — [docs](https://docs.projectdiscovery.io/opensource/nuclei/running)
- By my regex count, about **2,206 of 12,442** HTTP templates meet that rule without `flow`: technologies 620, exposed-panels 587, osint 399, exposures 226, misconfiguration 177, takeovers 72, CVEs 53. — rule in [compile.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/templates/compile.go)
- ZAP's release passive add-on has 55 `*ScanRule.java` files. — [pscanrules](https://github.com/zaproxy/zap-extensions/tree/main/addOns/pscanrules/src/main/java/org/zaproxy/zap/extension/pscanrules)
- Problems fixed only on dev (reported against dev; the first two also match the v3.11.1 source): files not ending `.txt` silently skipped ([#8720](https://github.com/projectdiscovery/nuclei/issues/8720)); path is the whole file, host empty and `matched-at` the file path ([#8718](https://github.com/projectdiscovery/nuclei/issues/8718)); fails when a response body contains `HTTP/` ([#7924](https://github.com/projectdiscovery/nuclei/issues/7924)). Files of 5 MB or more are skipped ([request.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/protocols/offlinehttp/request.go)).

**Outbound traffic and how to stop it**

| Channel | Default | What goes out | Turn off |
|---|---|---|---|
| Interactsh OAST | **On** | Registers with one of `oast.pro, oast.live, oast.site, oast.online, oast.fun, oast.me`, then polls every 5 s; the target's DNS/HTTP callbacks land there. The SSRF templates embed the target hostname in the lookup (`{{FQDN}}.{{interactsh-url}}`). The client is created only when a template first needs a URL. [client.go](https://github.com/projectdiscovery/interactsh/blob/v1.3.1/pkg/client/client.go), [interactsh.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/protocols/common/interactsh/interactsh.go), [blind-ssrf](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/ssrf/blind-ssrf.yaml) | `-ni` (also excludes OAST templates), or self-host with `-iserver` / `-itoken` |
| Version check | **On** | GET to `api.pdtm.sh` with OS, arch, Go version, Nuclei version, a **hashed machine ID** and utm source. [versioncheck.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/installer/versioncheck.go), [utils update.go](https://github.com/projectdiscovery/utils/blob/v0.11.1/update/update.go) | `-duc` |
| Template install/update, ignore-file refresh | **On** | Downloads templates if missing or outdated at startup. The binary itself only updates with `-update`. [runner.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/runner/runner.go) | `-duc`, with own templates via `-ud` or `NUCLEI_TEMPLATES_DIR` |
| Cloud upload | **Off** | Findings to ProjectDiscovery Cloud if `-dashboard`, `-scan-id` or `ENABLE_CLOUD_UPLOAD` is set and credentials exist. [runner.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/internal/runner/runner.go) | leave unset; scrub the child's environment |
| Usage analytics | None found | My search of the v3.11.1 source for analytics/telemetry found only the version check. | – |
| Third parties in templates | Per template | `generic-rfi` points targets at `rfi.nessus.org`; redirect templates use `oast.me`. [generic-rfi](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/dast/vulnerabilities/rfi/generic-rfi.yaml) | exclude or edit |

**Memory, CPU, startup** (no official figure found; these are dated data points)
- Validating the full template set took 2.49 s wall (3.16 s user CPU), with 682.7 MiB cumulative allocation (not peak), in a Sept 2025 PR benchmark with warm-up runs. — [PR #6504](https://github.com/projectdiscovery/nuclei/pull/6504)
- Since v3.6.0 a metadata cache at `~/.cache/nuclei/index.gob` speeds up filtered loads. — [PR #6630](https://github.com/projectdiscovery/nuclei/pull/6630)
- Heap during template loading reached 423+ MiB in Nov 2025, before a fix. — [#6583](https://github.com/projectdiscovery/nuclei/issues/6583)
- Long-lived SDK engine: 35 MB baseline, 391 MB after 3 calls, 804 MB after 30. Fixed in v3.11.1. — [#7569](https://github.com/projectdiscovery/nuclei/issues/7569), [PR #7608](https://github.com/projectdiscovery/nuclei/pull/7608)
- Older: SDK with standard templates on 115-380 hosts was OOM-killed at 8 and 16 GB (Feb 2024, v3.1.8). — [#4756](https://github.com/projectdiscovery/nuclei/issues/4756)
- **Open**: daily fatal access violation on Windows Server 2025, v3.9.0, run as a child process with the full template set over 256 hosts, about 8,100 goroutines at crash. — [#7630](https://github.com/projectdiscovery/nuclei/issues/7630)

### Inferences
- Suggested baseline: `nuclei -im jsonl -l reqs.jsonl -dast -t <bundled>/dast -jsonl -silent -duc -ni -ot -rl 20 -c 5 -fuzz-param-frequency 100000 -fuzz-scope <regex>`, with a private config directory. Turn OAST on only with explicit user consent, preferably to a self-hosted server.
- With `-ni`, blind command injection, blind SSRF, blind XXE and most engine-specific SSTI checks go away, leaving a very small set.
- The user's own Nuclei config may be picked up by the child, so isolate it (`NUCLEI_CONFIG_DIR`, and probably HOME/XDG paths). If that directory has no `.nuclei-ignore`, the exclusions would not apply, so ship one deliberately.
- Loading only `dast/` (about 1% of the YAML bytes, 58 non-headless files) should be far lighter than the full set; expect process start and the 5 s OAST cool-down to dominate.
- `-passive` would add technology/panel/secret fingerprinting to proxy history, not ZAP-style header/cookie/CSP hygiene checks. Writing those natively in Rust looks cheaper than spawning Nuclei per response.

### Gaps
- No measured RAM, CPU or startup time for a `dast/`-only run. This needs a local measurement.
- ProjectDiscovery's retention policy for public interactsh servers was not found on the pages read.
- Whether headless mode downloads a browser when none is installed was not checked.

## 5. Unpacked size, slimmer builds, library use

### Takeaway
Expect about **130-145 MB unpacked**, more than twice the host app's 59 MB. There is no supported slim build, and embedding the Go library in a Rust app has little to offer over a child process.

### Cited Findings
- Release zips for v3.11.1: macOS arm64 43.6 MB, macOS x64 47.2 MB, Linux x64 46.1 MB, Linux arm64 41.4 MB, Windows x64 46.1 MB. The brief's 41-47 MB is confirmed. — [v3.11.1 release](https://github.com/projectdiscovery/nuclei/releases/tag/v3.11.1)
- Homebrew's v3.11.1 bottle metadata gives installed sizes: macOS arm64 134.8 MB (Tahoe) and 129.8 MB (Golden Gate); macOS x64 145.0 MB; Linux x64 144.5 MB; Linux arm64 131.9 MB. — [GHCR manifest](https://ghcr.io/v2/homebrew/core/nuclei/manifests/3.11.1) (needs an anonymous token)
- Official builds are already stripped (`-s -w`) with `CGO_ENABLED=0`. — [.goreleaser.yml](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/.goreleaser.yml)
- Build tags in the source cover only go-fuzz, stats, local headless and platforms; none removes protocols. The engine needs Go 1.26 and lists over 400 modules in `go.mod`. — [go.mod](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/go.mod)
- A Go SDK exists (`lib/`), with simple and thread-safe engines. — [lib README](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/lib/README.md)
- Memory and goroutine leaks in long-running embedded use were reported and fixed in June 2026 (v3.10.0). — [#7503](https://github.com/projectdiscovery/nuclei/issues/7503), [v3.10.0](https://github.com/projectdiscovery/nuclei/releases/tag/v3.10.0)

### Inferences
- Homebrew builds are its own compilation, so official binaries may differ by some megabytes.
- Bundling engine plus `dast/` roughly triples install size (59 MB to about 190-205 MB). Downloading the engine on first use, or using a user-installed copy, avoids this.
- A slim build means forking to cut the JavaScript, code, headless, cloud and reporting packages, then tracking a fast-moving upstream. Not attractive for a small team.
- Calling the Go SDK from Rust would need a cgo C-archive, a second runtime and garbage collector in-process, and would let a Nuclei panic take down the app. A child process is safer.

### Gaps
- Unpacked Windows x64 size not found (metadata only covers macOS and Linux).
- No published size for any stripped-down build.

## 6. Licence, redistribution, signing and code-execution risk, CVEs

### Takeaway
Engine and templates are both MIT, so bundling them with an AGPL-3.0 app is allowed if the notices are kept. The security risk is real but manageable by shipping only `dast/`, never passing `-code`, and staying on a current release.

### Cited Findings
- Both repositories are MIT, "Copyright (c) 2025 ProjectDiscovery, Inc." The licence requires its notice to be included in copies. — [engine licence](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/LICENSE.md), [templates licence](https://github.com/projectdiscovery/nuclei-templates/blob/fe742faafdd348e7b071e5736aaf9a2db5172c93/LICENSE.md)
- `code` templates run commands on the **scanning machine**. They need `-code` and a valid signature. — [capability.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/templates/capability.go), [loader.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/catalog/loader/loader.go)
- `javascript` templates need no opt-in flag, but since v3.11.0 unsigned ones are skipped; official ones are pre-signed. — [v3.11.0 notes](https://github.com/projectdiscovery/nuclei/releases/tag/v3.11.0)
- Unsigned plain HTTP templates still run unless `-disable-unsigned-templates` is set. — [loader.go](https://github.com/projectdiscovery/nuclei/blob/v3.11.1/pkg/catalog/loader/loader.go)

| CVE | Severity | Fixed in | Issue |
|---|---|---|---|
| [CVE-2026-76819](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-vxg7-f2jj-jmqm) | High | 3.10.0 | Arbitrary code execution through the Goja JavaScript engine |
| [CVE-2026-76802](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-jpf4-98qj-qr67) | Medium | 3.10.0 | Command execution: **`-dast` bypassed code-template signature check** |
| [CVE-2026-76805](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-jpvm-9frm-hjcq) | Medium | 3.10.0 | **Environment variables disclosed via response-derived data in DAST mode** |
| [CVE-2026-76803](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-xhmx-w2j4-rw3q) | Medium | 3.10.0 | Local file read via MySQL client sandbox bypass |
| [CVE-2026-76804](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-qgw5-7j4f-fg97) | Medium | 3.10.0 | Local file read via workflow gate bypass |
| [CVE-2026-41646](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-29rg-wmcw-hpf4) | Medium | 3.8.0 | Local file read via `require()` |
| [CVE-2026-41645](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-jm34-66cf-qpvr) | Medium | 3.8.0 | Environment variable disclosure via response-derived DSL |
| [CVE-2024-43405](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-7h5p-mmpp-hgmm) | High | 3.3.2 | Template signature verification bypass |
| [CVE-2024-40641](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-c3q9-c27p-cw9h) | High | 3.3.0 | Unsigned code templates run through workflows |
| [CVE-2024-27920](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-w5wx-6g2r-r78q) | High | 3.2.0 | Unsigned code templates run through workflows |
| [CVE-2023-37896](https://github.com/projectdiscovery/nuclei/security/advisories/GHSA-2xx4-jj5v-6mff) | Medium | 2.9.9 | Sandbox restriction bypass |

### Inferences
- MIT is compatible with AGPL-3.0, and a separate process exchanging files is a loose coupling anyway. This is a reading of the licences, not legal advice.
- Two of the 2026 CVEs were specific to DAST mode, and the unreleased #8054 fix is the same family (request data evaluated as template code). Run the child with a scrubbed environment, a private working directory, no `-code`, no `-lfa` and no `-env-vars`.
- Editing an official template breaks its signature. That does not matter for HTTP templates unless `-dut` is used, but a private pack would need its own signing key if it is.

### Gaps
- Licences of the engine's bundled Go dependencies were not audited; the host would need a third-party notices file.
- No statement found on use of the Nuclei name or logo.

## 7. Release cadence and breaking changes, 2025-2026

### Takeaway
Cadence was fast (19 releases in 2025) but has stalled: 7 in 2026 and none since 8 August, while `dev` moved 1,360 commits ahead. Templates still ship every one to three weeks.

### Cited Findings
- Engine releases: 19 in 2025 (v3.3.8 to v3.6.2); 2026: v3.7.0 (28 Jan), v3.7.1 (5 Mar), v3.8.0 (18 Apr), v3.9.0 (10 Jun), v3.10.0 (30 Jun), v3.11.0 (6 Jul), v3.11.1 (8 Aug). — [releases](https://github.com/projectdiscovery/nuclei/releases)
- `dev` is 1,360 commits ahead of v3.11.1 and still carries version string `v3.11.1`. — [compare](https://github.com/projectdiscovery/nuclei/compare/v3.11.1...dev)
- Recent template releases: v10.5.0 (5 Oct), v10.5.1 (23 Oct), v10.5.2 (12 Nov), v10.5.3 (27 Nov), v10.5.4 (4 Dec 2026). — [template releases](https://github.com/projectdiscovery/nuclei-templates/releases)
- Only declared breaking change found: v3.11.0 requires signatures on custom `javascript:` templates. — [v3.11.0](https://github.com/projectdiscovery/nuclei/releases/tag/v3.11.0)
- Behaviour changes worth noting: v3.10.0 centralised opt-in gating and rejects request-conditions in fuzzing; v3.9.0 rejects unknown fields in JSON templates. — [v3.10.0](https://github.com/projectdiscovery/nuclei/releases/tag/v3.10.0), [v3.9.0](https://github.com/projectdiscovery/nuclei/releases/tag/v3.9.0)
- DAST fixes landed in v3.8.0: concurrent-map crash in multipart fuzzing, `part: request` with `mode: multiple` being skipped, path mutation. — [v3.8.0](https://github.com/projectdiscovery/nuclei/releases/tag/v3.8.0)

### Inferences
- The volume of input/fuzzing bugs filed and fixed between October and December 2026 suggests this area was lightly exercised before, and that the next release will change behaviour substantially. A decision made on v3.11.1 should be re-tested on it.
- Building from `dev` gets the fixes but means shipping an unreleased snapshot. Pinning v3.11.1 means working around the bugs in section 3.
- Pin the engine and template versions together and disable self-update, so results stay reproducible.

### Gaps
- No announced date or version for the next engine release found.
- Release notes for v3.4.1-v3.4.10, v3.5.1, v3.6.1, v3.6.2 and v3.7.1 were not read; smaller behaviour changes there may be missing.
