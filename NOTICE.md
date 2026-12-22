# Notice

RustSuite is a modified version of [Open Suite](https://github.com/scottsturrock/open-suite) by
Scott Sturrock and its contributors, released under the GNU Affero General Public License v3.0
(see `LICENSE`). RustSuite is released under the same licence.

Changes from Open Suite (2026):

- Rewritten from Java and Swing in Rust with GPUI.
- Renamed RustSuite.
- Reduced to the Proxy, Repeater, Intruder and Target tools: the scanner, extensions, session
  handling and the other tools were removed.
- Added: the AI Agent, an MCP client and server, and custom colour themes.
- Project files use their own format; files written by Open Suite cannot be opened.

The AI Agent talks to model providers through [Rig](https://github.com/0xPlaygrounds/rig) (MIT licence) and to MCP servers through
[rmcp](https://github.com/modelcontextprotocol/rust-sdk) (Apache License 2.0), both unmodified.

The application icon (`icon/rustsuite.svg`) is RustSuite's own drawing, released under the same licence.
RustSuite is not affiliated with the Rust Foundation or the Rust project.
