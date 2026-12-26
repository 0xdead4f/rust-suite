# Notice

RustSuite is a modified version of [Open Suite](https://github.com/scottsturrock/open-suite) by
Scott Sturrock and its contributors, released under the GNU Affero General Public License v3.0
(see `LICENSE`). RustSuite is released under the same licence.

Changes from Open Suite (2026):

- Rewritten from Java and Swing in Rust with GPUI.
- Renamed RustSuite.
- Reduced to the Proxy, Repeater, Intruder and Target tools: its scanner, extensions, session
  handling and the other tools were removed.
- Added: the AI Agent, an MCP client and server, custom colour themes, the Issue tool, and a Scanner
  tool of its own.
- Project files use their own format; files written by Open Suite cannot be opened.

The AI Agent talks to model providers through [Rig](https://github.com/0xPlaygrounds/rig) (MIT licence) and to MCP servers through
[rmcp](https://github.com/modelcontextprotocol/rust-sdk) (Apache License 2.0), both unmodified.

The rules of the passive and active scans and the crawler (`crates/rustsuite-core/src/scanner` and `crawler`) are ported to Rust from
[ZAP](https://github.com/zaproxy/zaproxy) by Checkmarx, its `zaproxy` and [`zap-extensions`](https://github.com/zaproxy/zap-extensions)
repositories. Copyright the ZAP Development Team, released under the Apache License 2.0 (see `licenses/Apache-2.0.txt`), and changed:
rewritten in Rust for RustSuite's own messages, history and findings. Names, descriptions and patterns of the rules, and the tests, come from
there. In them:

- The rules that find private addresses and session ids in URLs, and how a charset is read from a header, come from Paros, copyright (C)
  2003-2004 Chinotec Technologies Company, which ZAP is a fork of, released under the Clarified Artistic License.
- The list of vulnerable JavaScript libraries is that of [Retire.js](https://github.com/RetireJS/retire.js), copyright 2026 Erlend Oftedal,
  released under the Apache License 2.0.
- How the crawler resolves an address comes from [HtmlUnit](https://github.com/HtmlUnit/htmlunit), copyright (c) 2002-2012 Gargoyle Software
  Inc., and how it writes one from [crawler4j](https://github.com/yasserg/crawler4j) by Yasser Ganjisaffar, both released under the Apache
  License 2.0.

RustSuite is not affiliated with ZAP.

The application icon (`icon/rustsuite.svg`) is RustSuite's own drawing, released under the same licence.
RustSuite is not affiliated with the Rust Foundation or the Rust project.
