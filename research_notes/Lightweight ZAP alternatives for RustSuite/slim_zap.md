# Slim ZAP: how small can ZAP be as a headless scan engine behind another desktop app?

State as of 22 December 2026. MB = 10^6 bytes unless "MiB" is written. "Verified" = read from the primary source (GitHub/Docker/Maven/Adoptium metadata, build files, HTTP headers). "Inferred" items are only in the Inferences sections. Nothing was installed, run or scanned, and no ZAP package was downloaded, so every slim size is an estimate, not a build result.

**Short answer to "is ZAP really too big, or only its default package?"** Both. The default package is about twice as big as a headless engine needs: roughly 122 MB of its 307 MB of add-ons is browser automation. But the floor stays high. An unmodified minimal add-on set plus a stock Java runtime comes to about **130-136 MB compressed** per platform. A patched build with a trimmed runtime might reach **about 92-106 MB**. Against a 23 MB host installer that is still a 5-6.6x increase.

| Variant (estimate, compressed) | ZAP part | + Java runtime | Total |
|---|---|---|---|
| Official Core zip + stock Temurin 17 JRE (both sizes published) | 110.4 | 42.8 mac / 46.7 Linux / 43.9 Win | 153 / 157 / 154 |
| A. Core zip minus unneeded add-ons, no code change | 87-89 | stock, as above | 130-132 / 134-136 / 131-133 |
| B. A + one platform's native libs only + trimmed runtime | 75-78 mac, 80-83 Linux, 76-79 Win | 30-40 (weakest input) | 105-118 / 110-123 / 106-119 |
| C. B + patched rules, no OAST or database add-on (mac) | 62-66 | 30-40 | 92-106 |

Arithmetic is under question 2 (ZAP part) and question 3 (runtime).

## What takes up the space in the ZAP Core and full packages?

### Takeaway
Add-ons are the bulk, not the core program. The main jar and its libraries are only about 22 MB. The full package bundles 307 MB of add-ons, led by Selenium, webdrivers, GraalJS, network and database. Core bundles 97 MB, of which three add-ons (network, database, reports) make up 66 MB.

### Cited Findings

**Package sizes, ZAP 2.17.1, published 2026-11-29 (verified; the 252-304 MB and 110 MB figures in the brief are correct)** — [GitHub release API](https://api.github.com/repos/zaproxy/zaproxy/releases/latest)

| Asset | MB |
|---|---|
| Core.zip | 110.4 |
| Linux.tar.gz | 252.4 |
| unix.sh installer | 255.5 |
| Windows x64 installer | 265.1 |
| macOS Intel dmg | 283.0 |
| macOS arm64 dmg | 287.3 |
| Crossplatform.zip | 304.4 |

- The download page shows the same files in MiB (Core 105, Linux 241, Crossplatform 290). It says macOS includes Java 17, while Windows and Linux need Java 17 or higher installed — [ZAP download page](https://www.zaproxy.org/download)
- The macOS build adds a full Temurin JRE (17.0.21.1+2) inside the app — [distributions.gradle.kts, v2.17.1](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/buildSrc/src/main/kotlin/org/zaproxy/zap/distributions.gradle.kts)
- The weekly package is larger, at 332.9 MB (D-2026-12-14) — [ZapVersions.xml](https://raw.githubusercontent.com/zaproxy/zap-admin/master/ZapVersions.xml)

**Which add-ons go where.** The list of bundled add-ons, with a `core: true` flag for those in Core, is in [main-add-ons.yml, v2.17.1](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/main-add-ons.yml). I took each size from the Content-Length header of the exact release URL in that file.
- All bundled add-ons: 307.2 MB. Core-flagged add-ons: 97.2 MB.

| Add-on (version in 2.17.1) | MB | In Core? |
|---|---|---|
| selenium 15.61.0 | 37.63 | no |
| graaljs 0.14.0 | 27.83 | no |
| webdrivermacos 235 | 26.77 | no |
| network 0.33.0 | 26.14 | **yes** |
| webdriverwindows 236 | 25.51 | no |
| database 0.9.0 | 23.34 | **yes** |
| webdriverlinux 235 | 18.16 | no |
| reports 0.46.0 | 16.81 | **yes** |
| soap 32 | 13.15 | no |
| openapi 58 | 12.02 | no |
| commonlib 1.44.0 | 11.72 | **yes** |
| spiderAjax 23.33.0 | 7.80 | no |
| client 0.35.0 | 6.46 | no |
| scripts 45.20.0 | 5.83 | no |
| graphql 0.35.0 | 5.74 | no |
| pscanrules 79 | 5.66 | **yes** |
| ascanrules 84 | 5.08 | **yes** |
| zest 48.14.0 | 3.49 | no |
| automation 0.62.0 | 2.18 | no |
| hud 0.19.0 | 1.38 | no |
| help 23 | 0.65 | yes |

- Other Core add-ons are each about 1.2 MB or less: spider 1.20, gettingStarted 0.97, oast 0.92, quickstart 0.81, diff 0.69, pscan 0.69, tips 0.58, bruteforce 0.56, scanpolicies 0.34, callhome 0.33, invoke 0.32, reveal 0.24, onlineMenu 0.21 — same sources.
- HUD and help are small (1.4 and 0.65 MB). They are not the cause of the size.
- The OS-specific packages leave out the other systems' webdrivers; the Crossplatform zip holds all three — [distributions.gradle.kts](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/buildSrc/src/main/kotlin/org/zaproxy/zap/distributions.gradle.kts)

**Core program**
- Main jar: 5.48 MB for 2.17.0 (2.17.1 was not on Maven Central when checked) — [Maven Central](https://repo1.maven.org/maven2/org/zaproxy/zap/2.17.0/)
- Runtime libraries: 16.19 MB in total, for the libraries declared in [zap.gradle.kts](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/zap.gradle.kts), summed from Maven Central headers. Largest: log4j-core 2.02, hsqldb 1.66, jfreechart 1.65, swingx 1.50, rsyntaxtextarea 1.35, flatlaf 1.05.
- Language files: 11.5 MB uncompressed in the source tree — [repository tree, v2.17.1](https://api.github.com/repos/zaproxy/zaproxy/git/trees/v2.17.1?recursive=1)
- [bom.json](https://github.com/zaproxy/zaproxy/releases/download/v2.17.1/bom.json) lists 95 components but has no sizes, covers only the core (not add-ons), and includes build and test tools such as JUnit, Mockito and launch4j. It is not a list of what ships.

**Inside the big "unavoidable" add-ons**
- database bundles DataNucleus, Flyway and SQLite JDBC — [database.gradle.kts](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/database/database.gradle.kts). The [sqlite-jdbc 3.55.0.0](https://repo1.maven.org/maven2/org/xerial/sqlite-jdbc/3.55.0.0/) jar alone is 12.39 MB because it carries native libraries for every platform. Published split jars: no natives 0.25 MB, mac 1.34, Linux 6.58, Windows 2.40.
- network bundles BouncyCastle, Netty, HttpClient 5 and Brotli natives for four platforms — [network.gradle.kts](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/network/network.gradle.kts). BouncyCastle [bcprov 1.87](https://repo1.maven.org/maven2/org/bouncycastle/bcprov-jdk18on/1.87/) alone is 7.34 MB.
- selenium pulls in [selenium-manager 4.55.0](https://repo1.maven.org/maven2/org/seleniumhq/selenium/selenium-manager/4.55.0/), 10.98 MB.

### Inferences
- Browser automation in the full set: selenium 37.63 + three webdrivers 70.44 + spiderAjax 7.80 + client 6.46 + domxss 0.29 = **122.6 MB, or 40% of bundled add-on bytes**.
- Check of the sums: Core add-ons 97.24 + libraries 16.19 + main jar 5.48 = 118.9 MB, plus roughly 3 MB for compressed language files, against a real zip of 110.4 MB. The zip re-compresses the add-on files slightly, by a factor of about (110.4 - 3) / 118.9 = 0.90. I use this factor for the upper end of the estimates below.

### Gaps
- I did not open the zip, so the split inside each add-on is based on declared dependencies and Maven sizes, not a file listing.

## Which add-ons are the minimum for active scan, passive scan and API or automation use?

### Takeaway
Eight add-ons, 73.9 MB: network, database, commonlib, pscanrules, ascanrules, oast, pscan, callhome. The API and the active scan engine are in the core program. Adding the automation framework costs only 2.2 MB, and HAR import 1.2 MB.

### Cited Findings
- ZAP **refuses to start without two add-ons**: `callhome` and `network`. They are hard-coded as mandatory — [ControlOverrides.java](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/java/org/zaproxy/zap/control/ControlOverrides.java); a missing one throws an exception — [AddOnCollection.java](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/java/org/zaproxy/zap/control/AddOnCollection.java)
- Declared dependencies (these load the large ones):
  - ascanrules needs commonlib, network, oast — [ascanrules.gradle.kts](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/ascanrules/ascanrules.gradle.kts)
  - oast needs database and network — [oast.gradle.kts](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/oast/oast.gradle.kts)
  - pscanrules needs commonlib and pscan. A code comment says pscan is "not an actual dependency (yet)" — [pscanrules.gradle.kts](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/pscanrules/pscanrules.gradle.kts)
  - automation needs commonlib and network — [automation.gradle.kts](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/automation/automation.gradle.kts)
- None of these needs Selenium. The DOM XSS rule (`domxss`) does — [ZapVersions-2.17.xml](https://raw.githubusercontent.com/zaproxy/zap-admin/master/ZapVersions-2.17.xml)
- Optional rule packs, current sizes: ascanrulesBeta 1.89, pscanrulesBeta 0.60, pscanrulesAlpha 0.55, sqliplugin 0.54, ascanrulesAlpha 0.40, retire 1.06, exim 1.17 MB — [ZapVersions-2.17.xml](https://raw.githubusercontent.com/zaproxy/zap-admin/master/ZapVersions-2.17.xml)
- The core API can receive requests from another tool through `sendRequest` and `sendHarRequest` — [CoreAPI.java](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/java/org/zaproxy/zap/extension/api/CoreAPI.java). So a host with its own proxy and history does not need ZAP's spider to feed it.
- Three release-status active rules use OAST: Log4Shell, XXE and blind SSTI. In the XXE rule the out-of-band parts are skipped if the OAST extension is absent (null check) — [XxeScanRule.java](https://raw.githubusercontent.com/zaproxy/zap-extensions/main/addOns/ascanrules/src/main/java/org/zaproxy/zap/extension/ascanrules/XxeScanRule.java)
- Add-ons can be removed or added from the command line with `-addonuninstall`, `-addoninstall` and `-addonupdate`; `-silent` stops unsolicited requests, including update checks — [ZAP command line docs](https://www.zaproxy.org/docs/desktop/cmdline/)

### Inferences
**Variant A, no code change**
- Minimum set, versions in 2.17.1: network 26.140 + database 23.343 + commonlib 11.720 + pscanrules 5.659 + ascanrules 5.080 + oast 0.919 + pscan 0.686 + callhome 0.327 = **73.87 MB**.
- Removed from Core: 97.24 - 73.87 = 23.37 MB (mostly reports, 16.8).
- ZAP part: 110.39 - 23.37 = **87.0 MB**; with the 0.90 re-compression factor, 110.39 - 21.1 = **89.3 MB**.
- With automation (2.18) and exim (1.17) add about 3 MB.

**Variant B, repackaged for one platform**
- macOS arm64: SQLite 12.39 - 0.25 - 1.34 = 10.80, Brotli natives for three other platforms 1.24; total saving 12.0 MB → **75-78 MB**.
- Linux saves 6.8 MB → 80-83 MB. Windows saves 11.0 MB → 76-79 MB.
- This means altering the add-on files, so hashes no longer match the published ones and add-on updates would undo it.

**Variant C, patched rules**
- Dropping oast and database saves a further 24.3 MB → **62-66 MB** on macOS.
- It needs a rebuild of ascanrules with the OAST references removed from the three rules, and it loses out-of-band detection (blind XXE, Log4Shell, blind SSTI). It is a fork to maintain. ascanrules had a new version on 2026-12-02, so rebuilds would be frequent.

**General**
- Removing the Swing libraries (about 6 MB) is not realistic. Core classes import Swing directly, for example [ExtensionAutoUpdate.java](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/java/org/zaproxy/zap/extension/autoupdate/ExtensionAutoUpdate.java).

### Gaps
- No one appears to have published a tested minimal add-on list. The set above comes from declared dependencies and has not been run.
- I checked the null handling in the XXE rule only, not in the Log4Shell and SSTI rules.

## What does ZAP need from Java, how big is a trimmed runtime, and has anyone published a slim ZAP?

### Takeaway
Java 17 or newer. A stock Temurin 17 JRE is 43-47 MB compressed, and trimming saves little because ZAP needs the desktop (Swing/AWT) module even in daemon mode. The official "bare" Docker image is not slim: 392 MB compressed, holding the full Linux package. I found no jlink, GraalVM or stripped ZAP build.

### Cited Findings

**Java version**
- ZAP 2.16.0 and later needs at least Java 17; newer versions should work — [ZAP FAQ](https://www.zaproxy.org/faq/what-versions-of-java-are-supported/)

**Stock JRE sizes, compressed download** — [Adoptium API, Java 17](https://api.adoptium.net/v3/assets/latest/17/hotspot?vendor=eclipse), [21](https://api.adoptium.net/v3/assets/latest/21/hotspot?vendor=eclipse), [25](https://api.adoptium.net/v3/assets/latest/25/hotspot?vendor=eclipse)

| Version | macOS arm64 | Linux x64 | Windows x64 |
|---|---|---|---|
| 17.0.21.1+2 | 42.8 MB | 46.7 MB | 43.9 MB |
| 21.0.13.1+2 | 47.9 MB | 52.2 MB | 49.1 MB |
| 25.0.5.1+2 | 56.3 MB | 61.8 MB | 58.6 MB |

**Published jlink sizes**
- 46-48 MB on disk with `java.desktop, java.management, java.naming, java.security.jgss, java.security.sasl, java.sql, jdk.unsupported`, stripped and `--compress 2`, OpenJDK 11.0.1 (2018-2019). The same command gave 641 MB on a JDK whose native libraries carried debug symbols, so the source JDK matters — [Red Hat Bugzilla 1652177](https://bugzilla.redhat.com/show_bug.cgi?id=1652177)
- A Java desktop app's AppImage fell from 76 MB to 37 MB with a runtime of `java.base, java.datatransfer, java.desktop, java.logging, java.xml` (JDK 11, OpenJ9). The page does not say exactly what was measured — [AppImageKit wiki](https://github.com/AppImage/AppImageKit/wiki/Bundling-Java-apps)
- `java.base` only: about 24 MB on Windows — [Microsoft Learn, updated 2026-01-28](https://learn.microsoft.com/en-us/java/openjdk/java-jlink-runtimes)

**Why the desktop module stays**
- Daemon mode stops the window from being created, but the code still loads classes that import Swing/AWT. ZAP deliberately does not force Java's headless mode — [HeadlessBootstrap.java](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/java/org/zaproxy/zap/HeadlessBootstrap.java)

**Published "slim" builds**
- `zaproxy/zap-bare` 2.17.1: **392.5 MB compressed**, amd64 only — [Docker Hub API](https://hub.docker.com/v2/repositories/zaproxy/zap-bare/tags). For comparison, zap-stable is 1,083 MB amd64 / 1,050 MB arm64 — [Docker Hub API](https://hub.docker.com/v2/repositories/zaproxy/zap-stable/tags)
- Its layers, from the registry manifest: Alpine 3.9, runtime dependencies 19.5, Java 47.3, bash/curl 1.5, **ZAP 320.4 MB** — [Docker Hub, zap-bare](https://hub.docker.com/r/zaproxy/zap-bare/tags)
- The reason: its Dockerfile unpacks the full Linux package, runs an add-on update, and copies the result onto a Java 17 Alpine base. "Bare" means no browsers, Python or scan scripts, not fewer add-ons — [Dockerfile-bare](https://raw.githubusercontent.com/zaproxy/zaproxy/main/docker/Dockerfile-bare)
- ZAP's docs still call it "a very small Docker image" — [ZAP Docker docs](https://www.zaproxy.org/docs/docker/about/)
- The Snap package is 362.2 MB (2.17.0, amd64) — [Snap Store API](https://api.snapcraft.io/v2/snaps/info/zaproxy)
- Searching the ZAP issue tracker for "jlink" returned nothing, and "graalvm native" returned nothing relevant — [GitHub issue search](https://github.com/zaproxy/zaproxy/issues?q=jlink)

### Inferences
- Trimmed runtime in an installer: **30-40 MB compressed, low confidence**. Basis: under 37 MB in the AppImage case (an older, different JVM), and at most the stock 43-47 MB. The gain over the stock JRE is likely 5-15 MB.
- Totals, macOS arm64: A + stock JRE = 87.0 + 42.8 to 89.3 + 42.8 = **129.8-132.1 MB**. B + trimmed = 75 + 30 to 78.4 + 40 = **105-118 MB**. C + trimmed = 61.5 + 30 to 66.3 + 40 = **92-106 MB**.
- Module list to test first (not verified with jdeps): `java.desktop, java.sql, java.naming, java.management, java.logging, java.xml, java.net.http, jdk.unsupported, jdk.crypto.ec`.
- A native image is a poor fit. ZAP loads add-ons as jars at run time through its own class loaders, while GraalVM native image needs all code known at build time.
- The bare image's ZAP layer is 68 MB larger than the Linux package it unpacks. The likely cause is that updated add-ons are copied in next to the old ones. Not verified.

### Gaps
- Unpacked size of zap-bare: not published in the registry metadata, and I did not pull the image.
- No published jdeps module list for ZAP, and no compressed size for a Java 17+ jlink runtime with the desktop module.

## What do startup time and memory use look like in headless or daemon mode?

### Takeaway
There is no official startup figure or memory requirement. The one independent memory measurement found is 3.2 GB for ZAP against 0.94 GB for Nuclei in the same 2026 test. Plan for a heavy, slow-starting background process, and cap its heap.

### Cited Findings
- By default ZAP's launch script sets the Java heap limit to **one quarter of system memory**; passing `-Xmx` overrides it — [zap.sh, v2.17.1](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/zap/src/main/dist/zap.sh)
- Daemon mode "just removes the Swing UI, it doesnt reduce the memory usage very much" — Simon Bennetts, ZAP project lead, March 2016 (old) — [zaproxy-users](https://groups.google.com/g/zaproxy-users/c/M9YHTzlZQRA)
- The project declined to give system requirements in February 2023: advice is "really difficult", so test with your own workload — [zaproxy-users](https://groups.google.com/g/zaproxy-users/c/9-esltCh57w)
- `-lowmem` uses the database instead of memory where possible, and is still marked experimental — [ZAP command line docs](https://www.zaproxy.org/docs/desktop/cmdline/)
- Measured on DVWA in containers: **ZAP 91% CPU, 3.2 GB memory, 19,501 requests; Nuclei 0.92% CPU, 937 MB, 11,305 requests** (DASTestBed, ISDFS, March 2026; abstract only, tool versions not given) — [ISDFS 2026 abstract book](http://www.isdfs.org/2026/wp-content/uploads/2026/03/ISDFS2026-Program_and_ABSTRACT_Book-19.03.pdf)
- Startup: about 20-30 seconds for the Docker image, according to one training repository. This is anecdotal, not a benchmark — [SDET-trainee README](https://github.com/Namtran0410/SDET-trainee)

### Inferences
- Because the heap limit scales with the machine, a 32 GB workstation would allow an 8 GB heap. A host app should always pass its own `-Xmx`.
- Fewer add-ons should shorten startup, since ZAP loads whatever is in the plugin folder. No source measures by how much.

### Gaps
- No reliable startup benchmark and no idle-memory figure for a daemon with a reduced add-on set. Both need a local measurement.
- A dataset from October 2026 records peak memory for ZAP, Nuclei and Nikto, but inside a zip file I did not download — [Zenodo 23359901](https://zenodo.org/records/23359901)

## Licence and terms for redistributing a trimmed ZAP

### Takeaway
Redistribution of a trimmed ZAP is explicitly allowed. Do not use "ZAP" or "ZAPROXY" in the product name, and do not present it as an official or endorsed release. The code is Apache 2.0, but the bundle carries LGPL, GPL-with-exception and one unusual licence that need notices.

### Cited Findings
- "Any third party can rebundle and redistribute ZAP with any other components" provided they do not claim it is an official release or endorsed by the core team — [ZAP third-party engagement](https://www.zaproxy.org/third-party-engagement/)
- Third parties should not use "ZAP" or "ZAPROXY" in product names. The page adds that it is not a legal document. Being open about using ZAP is encouraged — [same page](https://www.zaproxy.org/third-party-engagement/)
- The project left OWASP in September 2023. It is controlled by the ZAP Core Team and supported by Checkmarx, which employs three of its members; hence "ZAP by Checkmarx" — [ZAP ownership](https://zaproxy.org/docs/zap-ownership)
- ZAP is Apache 2.0. Core libraries that are not plain Apache/MIT/BSD: JavaHelp (GPL + classpath exception), Jericho (EPL/LGPL), JFreeChart (LGPL), JGraphT (LGPL 2.1), SwingX (LGPL 2.1), XOM (LGPL), json-lib (MIT + "Good, Not Evil") — [LEGALNOTICE.md, v2.17.1](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/LEGALNOTICE.md)

### Inferences
- Running ZAP as a separate process over its HTTP API keeps it a separate program next to an AGPL-3.0 host, and Apache 2.0 is compatible with version 3 of the GNU licences anyway. This is a technical reading, not legal advice.
- json-lib's "Good, Not Evil" clause restricts use, so strict distributors (some Linux distributions) may object to bundling it. Downloading on demand avoids redistributing it at all.
- A bundled Java runtime (OpenJDK: GPLv2 with classpath exception) needs its own licence files kept in place.
- "Uses the ZAP engine" in a description looks acceptable; a feature or product named "ZAP Something" does not.

### Gaps
- I found no formal trademark registration or logo policy. The third-party page is the only naming guidance found.
- I did not audit licences inside each add-on.

## How do ZAP's detection results compare with lighter tools in independent tests?

### Takeaway
ZAP clearly beats Nuclei at finding unknown flaws in custom applications, but does not clearly beat Wapiti, which was nearly equal on OWASP Benchmark in 2024 and ahead in one 2025 test. Nuclei's low scores fit its purpose (known issues through templates). The tests are small, and none found states that it used ZAP 2.17.

### Cited Findings

**ZAP, Wapiti and Nuclei on OWASP Benchmark** (Linköping University master's thesis, 2024; ZAP 2.14.0, Wapiti 3.1.8, Nuclei 3.2.4; four categories, 1,478 test cases, no false positives from any tool) — [Chorell & Ekberg](https://liu.diva-portal.org/smash/get/diva2:1868722/FULLTEXT01.pdf)

| Recall | ZAP | Wapiti | Nuclei |
|---|---|---|---|
| Command injection | 0.54 | did not finish | 0.0 |
| Path traversal | 0.11 | 0.11 | 0.0 |
| SQL injection | 0.58 | 0.56 | 0.0 |
| XSS | 0.56 | 0.56 | 0.0 |
| Total (completed modules) | 0.49 | 0.47 | 0.0 |

- Nuclei was run with templates for unknown vulnerabilities, of which only 21 existed at the time. Wapiti was the fastest tool wherever it finished. On real applications ZAP reported the most findings and the most false positives — same source.

**Other studies**

| Test | Result | Source |
|---|---|---|
| DVWA, 103 request instances, March 2026 | ZAP: precision 0.70, recall 0.97, F1 0.82 (42 false positives). Nuclei: 1.00, 0.15, 0.25 | [ISDFS 2026 abstract book](http://www.isdfs.org/2026/wp-content/uploads/2026/03/ISDFS2026-Program_and_ABSTRACT_Book-19.03.pdf) |
| Small Flask app, 12 observable flaws, 10 runs, October 2026 preprint | ZAP 7 of 12, Nuclei 3, Nikto 2-3. Adding Nuclei or Nikto raised recall from 0.58 to 0.67 | [Zenodo 23359901](https://zenodo.org/records/23359901) |
| Reinforced WAVSEP, December 2025 master's project (versions not stated) | F1: Arachni 0.88, Wapiti 0.68, ZAP 0.55 | [Sharma, NCI](https://norma.ncirl.ie/9832/1/chetanyasharma.pdf) |

- In the WAVSEP test, ZAP led on SQL injection (F1 0.87, Wapiti 0.05) and XSS (0.97, Wapiti 0.62). It lost overall on path traversal (recall 0.12), a category holding 941 of the test cases — same source.

**ZAP alone on OWASP Benchmark v1.2** (true positive rate minus false positive rate; conference paper, April 2024) — [Potti et al.](https://arxiv.org/pdf/2501.05907)

| Category | ZAP 2.12.0 | ZAP 2.13.0 |
|---|---|---|
| Command injection | 62.7% | 44.4% |
| Path traversal | 13.5% | 15.0% |
| Secure cookie | 63.9% | 94.4% |
| SQL injection | 67.9% | 71.2% |
| XSS | 87.0% | 75.6% |

- One row of that paper has a count that does not add up (secure cookie, 2.12.0), so treat it with care.

**Sizes of lighter tools for comparison**
- Nuclei 3.11.1 (2026-08-08): 43.6 MB macOS arm64, 46.1 MB Linux and Windows x64, templates not included — [GitHub release](https://api.github.com/repos/projectdiscovery/nuclei/releases/latest)
- Dalfox 3.3.0 (2026-11-08, XSS only): 7.2 MB, Linux x86-64 musl — [GitHub release](https://api.github.com/repos/hahwul/dalfox/releases/latest)
- Wapiti 3.3.8 (2026-12-18): 0.9 MB package, but it needs Python and its dependencies — [GitHub release](https://api.github.com/repos/wapiti-scanner/wapiti/releases/latest)

### Inferences
- Slimmest no-code-change ZAP (about 130 MB) is about 3 times the Nuclei download, and roughly 3.4 times its memory in the DVWA test. What it buys is injection and XSS detection in custom apps, which Nuclei largely lacks.
- Weak path traversal recall (0.11-0.15) appears in three separate studies, so it is probably a real ZAP weakness on benchmark-style targets.
- These tests mostly depend on crawling. A host that feeds its own recorded traffic to the engine could see different results.

### Gaps
- No benchmark found states that it used ZAP 2.16 or 2.17. The WAVSEP project and the DASTestBed abstract do not give tool versions, and I could not check the versions behind the Zenodo record.
- A 2025 Springer paper testing ZAP, Wapiti, w4af and SCNR ([10.1007/s10207-025-01054-8](https://link.springer.com/article/10.1007/s10207-025-01054-8)) was behind a login redirect; I did not read its figures.

## Alternatives to bundling: download on demand, or connect to an installed ZAP

### Takeaway
Both are practical and keep the host installer at 23 MB. Best fit: detect an installed ZAP first, and otherwise offer an optional download of a pinned, hash-checked engine of about 130-157 MB.

### Cited Findings

**Download on demand**
- Every add-on in the 2.17 marketplace file has a URL, SHA-256 hash, size and dependency list, so a host can fetch only the ones it needs — [ZapVersions-2.17.xml](https://raw.githubusercontent.com/zaproxy/zap-admin/master/ZapVersions-2.17.xml)
- The Core zip is not listed in [ZapVersions.xml](https://raw.githubusercontent.com/zaproxy/zap-admin/master/ZapVersions.xml), but GitHub publishes its digest: `sha256:2701b3e6b2df74d6c68af6aa3a1bbe0185eb3ba56c304fd48e921c4beefa5070` — [GitHub release API](https://api.github.com/repos/zaproxy/zaproxy/releases/latest)
- Adoptium's API serves the matching Java runtime by version and platform — [Adoptium API](https://api.adoptium.net/v3/assets/latest/17/hotspot?vendor=eclipse)

**Connect to an installed ZAP**
- ZAP can run with `-daemon`, a separate home folder (`-dir`), and an API key set by `-config api.key=...` — [ZAP command line docs](https://www.zaproxy.org/docs/desktop/cmdline/)
- The macOS app keeps its Java in `ZAP.app/Contents/PlugIns/` and ZAP in `ZAP.app/Contents/Java/`, so a Mac user with ZAP installed needs no separate Java — [distributions.gradle.kts](https://raw.githubusercontent.com/zaproxy/zaproxy/v2.17.1/buildSrc/src/main/kotlin/org/zaproxy/zap/distributions.gradle.kts)
- Windows and Linux installs need Java 17 or higher already present — [ZAP download page](https://www.zaproxy.org/download)

### Inferences
- Unmodified download: Core 110.4 + JRE = 153.2 MB (macOS arm64), 157.1 (Linux), 154.3 (Windows). Nothing has to be forked, repackaged or redistributed, and hashes match the official ones.
- Deleting the unneeded Core add-ons after download saves disk space and startup work, not download size.
- For either route: use a private `-dir`, a random API key and port, bind to localhost, pass `-silent` so a pinned version does not update itself, and set `-Xmx`.
- An installed ZAP may be any version, so the host should check the version and add-ons through the API before scanning.
- The ZAP API is the same in all cases, so one adapter covers installed, downloaded and remote engines. Bundling can be decided later.

### Gaps
- I did not verify default install paths on Windows and Linux.
- I did not check signing or notarisation effects of launching a downloaded Java runtime from a signed macOS app.
