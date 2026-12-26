<h1 align="center">
  <img src="docs/banner.svg" width="100%" alt="RustSuite">
</h1>

<p align="center">
  <b>An AI-first, lightweight alternative to Burp Suite.</b><br>
  A minimal rewrite of Open Suite in Rust, with an AI agent that works in every tool.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/licence-AGPL--3.0-CE422B" alt="Licence: AGPL-3.0"></a>
  <a href="rust-toolchain.toml"><img src="https://img.shields.io/badge/Rust-1.100.1-CE422B?logo=rust" alt="Rust 1.100.1"></a>
  <a href="#build-and-run"><img src="https://img.shields.io/badge/macOS%20%7C%20Linux%20%7C%20Windows-2E120C" alt="macOS, Linux and Windows"></a>
</p>

<p align="center">
  <a href="#build-and-run">Build and run</a> ·
  <a href="#first-steps">First steps</a> ·
  <a href="#ai-agent">AI Agent</a> ·
  <a href="#use-it-from-claude-code">MCP server</a> ·
  <a href="#issue">Issue</a> ·
  <a href="#keys">Keys</a> ·
  <a href="#your-data">Your data</a> ·
  <a href="#development">Development</a>
</p>

RustSuite is [Open Suite](https://github.com/open-web-security/open-suite) rewritten in Rust with AI first: a native
desktop app for testing the security of web sites. It sits between your browser and the site you test, records every
request, and lets you change, repeat and automate them.

Ask its agent a question, and it does that work in front of you. It reads the traffic, signs in and clicks through the
site in a browser beside the chat, and hands you each finding with the requests that prove it.

![The agent has signed in to a shop in the browser beside the chat, and shows that one customer can read the order of another](docs/screenshots/agent.png)

<p align="center"><sub>The pictures on this page show a demo shop, and the agent's answers in them are scripted.</sub></p>

> [!IMPORTANT]
> Use RustSuite only on systems you own or have written permission to test.

## What it does

| Tool | Use it to |
|---|---|
| **AI Agent** | Ask a model of your choice about any request, or let it test the site in the tools below, with your permission. |
| **Proxy** | Intercept and edit HTTP and HTTPS requests, responses and WebSocket messages. Search the history, and change traffic as it passes with match and replace rules. |
| **Repeater** | Edit a request, send it again, over HTTP/2 where the server offers it, and step through the tab's history. |
| **Intruder** | Automate a request with Sniper, Battering ram, Pitchfork and Cluster bomb attacks. Twelve payload types, processing rules, grep columns and resource pools. |
| **Target** | See the site map built from your traffic, and set the scope: the agent keeps to it, and the other tools can be limited to it. |
| **Scanner** | Crawl a site from any request, let the passive rules of ZAP read all that is recorded without sending anything, and run its active rules against chosen requests to find holes like SQL injection and XSS. |
| **Issue** | Keep the findings of the project, yours, the agent's and the scanner's, with the requests that show them. |
| **MCP server** | Let Claude Code and other MCP clients read the traffic and use the Proxy, Repeater, Intruder and Target. |

| Proxy | Repeater |
|---|---|
| ![The HTTP history with a request and its response](docs/screenshots/proxy.png) | ![An edited request and the response to it](docs/screenshots/repeater.png) |
| **Intruder** | **Issue** |
| ![The results of an attack that tried 17 order numbers](docs/screenshots/intruder.png) | ![The findings of the project, one of them open with its description, fix and request](docs/screenshots/issue.png) |

## Build and run

There are no ready-made downloads yet, so you build it from this folder. Install [Rust](https://rustup.rs) and the
packages for your system below; the first build fetches the right Rust version by itself.

```sh
./build.sh     # release build in target/release/rustsuite
./run.sh       # start it; ./run.sh 1.5 draws it 1.5 times larger
```

| System | Also needed |
|---|---|
| macOS | Xcode Command Line Tools (`xcode-select --install`) |
| Debian, Ubuntu | `build-essential pkg-config perl libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libwayland-dev libfontconfig-dev libfreetype-dev zlib1g-dev` |
| Fedora | `gcc pkgconf-pkg-config perl perl-FindBin perl-IPC-Cmd perl-File-Compare perl-File-Copy libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel libX11-devel wayland-devel fontconfig-devel freetype-devel zlib-devel` |
| Arch | `base-devel pkgconf perl libxkbcommon libxkbcommon-x11 libxcb libx11 wayland fontconfig freetype2 zlib` |
| Windows | Visual Studio C++ build tools, Git Bash and Strawberry Perl, with `OPENSSL_SRC_PERL` set to its `perl.exe` |

<details>
<summary><b>Make a package to install or share</b></summary>

| Run | On | You get |
|---|---|---|
| `./package-macos.sh` | Apple Silicon Mac | `dist/rustsuite-macos-arm64.dmg` |
| `./package-appimage.sh` | Linux x86-64 | `dist/rustsuite-x86_64.appimage` |
| `./package-windows.sh` | 64-bit Windows, in Git Bash | `dist/rustsuite-windows-x64.zip` |

The packages are not signed by Apple or Microsoft, so allow the first start once: on macOS under **System Settings >
Privacy & Security > Open Anyway**, on Windows with **More info > Run anyway**. On Linux, `./install-desktop.sh` adds this
checkout to the application menu.

</details>

## First steps

**Capture a request**

1. Start RustSuite and choose a temporary project or a project file. The proxy listens on `127.0.0.1:8080`.
2. Open **Proxy > Intercept > Open browser**. RustSuite starts the Chrome, Chromium, Brave or (on Windows) Edge you have,
   already set up, and offers to download Chromium if there is none. Its window is in RustSuite's red, so that you can
   tell it from your own.
3. Browse the site. Its requests show up in **Proxy > HTTP history**. Right-click one to send it to another tool.

**Put the agent to work**

1. In **Settings > AI Agent > Models**, enter the key of a provider, then choose a model.
2. In **Target > Site map**, right-click the site and choose **Add to scope**. The agent sees only what is in scope and
   what you attach.
3. Right-click a request and choose **Ask AI**, or open the **AI Agent** tab and ask.

**Crawl a site**

1. Right-click a request, or a host in **Target > Site map**, and choose **Crawl from here**. **Scanner > Crawls > New crawl** starts
   at an address of your own.
2. The crawl stays on that host, and inside the scope when there is one. It submits the forms it finds with made-up values, so crawl only
   what you may change.
3. What it fetches is in **Target > Site map**, and Search finds it. The passive scan reads it, with all else you browse, and lists what it finds in
   **Issue**. Choose its rules in **Scanner > Passive scan**.

**Active scan a target**

1. Right-click one or more requests anywhere in the suite, or a host in **Target > Site map**, and choose **Active scan**. Confirm in the dialog.
2. It sends crafted requests to each parameter of those requests, and finds holes like SQL injection, cross-site scripting, path traversal,
   OS command injection and open redirects. **Only run it against sites you are allowed to test, as it sends attacks.**
3. What it finds is in **Issue**, with the attack requests that show it. Choose and tune its rules in **Scanner > Active rules**; only the
   release rules are on to begin with.

**To use your own browser**, set its HTTP and HTTPS proxy to `127.0.0.1:8080`, visit <http://rustsuite/> through it, and
install the CA certificate linked there. Remove the certificate when you are done testing.

**Render**, over a response, draws it as a browser would, from what was recorded: scripts are off, and nothing is sent
until you press **Load them** for the parts that are missing. Render and the agent start the same kind of
browser that **Open browser** finds or downloads.

## AI Agent

- **Bring any model.** Anthropic, OpenAI, Google Gemini, OpenRouter and others, Ollama and llama.cpp on your own
  computer, or any address that speaks the OpenAI or Anthropic format. For Claude you can also sign in with
  `ant auth login` in place of a key.
- **Browse together.** The agent works in tabs of a browser beside the chat: it reads pages, clicks and types. Watch it,
  take a page over, for example to sign in, and hand it back. **Browser**, over each chat, opens it for your own use too.
  Every request goes through the proxy and lands in HTTP history.
- **Scan in the background.** Right-click one or more requests and choose **AI scan**. A passive scan only reads what was
  recorded; an active one also sends test requests to the hosts you chose. It tells you when it is done.
- **Get findings with proof.** What the agent can show to be wrong is listed in the **Issue** tab, with the requests that
  show it.
- **Split large tasks.** It hands parts to subagents, which work side by side and report back. Four are built in:
  `general`, `scout`, `tester` and `verifier`.
- **See what it did.** Its steps are folded into one line, which opens to every one. **Trace**, over each chat, adds up
  tokens, cost and time, and lists the tools it used and the addresses it sent requests to or read. Click one to open its
  recorded requests and responses.
- **Steer each chat.** Set how long the model thinks before it answers. Edit a question or rerun it, also with another
  model: what came after it is replaced. Copy an answer or the whole chat as Markdown. The list shows which chats run,
  wait for you, failed or have a new answer.

Set it up in **Settings > AI Agent**:

| Page | What you set |
|---|---|
| Models | The provider, its key and the model |
| Prompt | The instructions of the agent, and those of background scans |
| Tools | For each tool: allow, ask first, or off |
| Subagents | Which there are, the model they use and how many work at once. Each of your own is a Markdown file |
| MCP | MCP servers whose tools the agent can use, and RustSuite's own server |
| Skills | Instructions for one kind of task, each a folder with a `SKILL.md` |

### What limits it

- **Scope.** It reads and sends only what is in **Target > Scope**, and what you attach yourself. With an empty scope it
  sees nothing. Pages in its browser load nothing from other hosts either, unless you allow a host for that chat.
- **Your permission.** It asks before it sends a request, opens or uses a page, or changes a setting or a proxy rule,
  until you allow that tool. It always asks before it changes the scope. So do its subagents. It adds notes, findings
  and tabs, and saves the project, without asking.
- **Bypass Permission.** Switch this on under the question to let one chat work without you. It asks for nothing, and
  nothing is blocked in its browser: pages load from any host, and it can follow them there, such as to sign in. It still
  opens and sends only what is in scope, and cannot change the scope. Tools that are off stay off. What only you can do,
  such as a CAPTCHA, it leaves and tells you at the end. The switch is off in every new chat, and again when you reopen
  the project.

> [!WARNING]
> - **An active scan sends without asking**, but only to the hosts named when you start it, and it reads no traffic of
>   others. It is told never to delete or flood, but a model can be wrong. Run it only where you may test.
> - **A chat set to Bypass Permission also runs the tools of your MCP servers without asking**, and can click and fill
>   in anything on pages it was led to. Use it where a wrong click does no harm.
> - **What the agent reads goes to the provider you chose**, and to that of any subagent with a model of its own. Check
>   that your engagement allows that, or use a local model.
> - A model or MCP server at an `http://` address is reached directly, without the proxies and host names in
>   **Settings > Network**.
> - An MCP server that runs as a program has your full rights on this computer. Add only those you trust.

### Use it from Claude Code

RustSuite is an MCP server too, so Claude Code and other MCP clients can read its history, send requests and run attacks.

1. Tick **Run the MCP server** in **Settings > AI Agent > MCP**.
2. Press **Copy setup command** and run what it copied, which looks like this:

   ```sh
   claude mcp add --transport http rustsuite http://127.0.0.1:8765/mcp --header "Authorization: Bearer <token>"
   ```

The server listens on this computer only and needs the token. A client gets the tools set to **Allow**, and those that
send requests unless they are off, but never the agent's browser, findings, subagents, skills or other MCP servers.
RustSuite does not ask before it sends a request for a client, so let your client ask.

## Issue

The **Issue** tab lists the findings of the project: what the agent reports, what the passive scan finds, and what you write down yourself.

- **Add one from a request.** Right-click requests anywhere and choose **Add to finding**, for a new finding or one you
  have. **New finding...** in the tab lets you choose the requests from the history.
- **Decide what it is.** Mark a finding as confirmed or as a false positive, and set its severity and confidence. The
  agent and the scanner only add requests to a finding you have changed, and do not report a false positive again.
- **Write it up.** Correct the description and the fix, both in Markdown, and add notes of your own.
- **Hand it on.** Copy one finding, or save all that are listed, as Markdown.

## Keys

| Key | Action |
|---|---|
| `Ctrl+K` | Command palette |
| `Ctrl+Shift+A` | Ask the AI Agent about the request |
| `Ctrl+R`, `Ctrl+I` | Send to Repeater, send to Intruder |
| `Ctrl+Space` | Send the Repeater request |
| `Ctrl+T`, `Ctrl+F` | Switch interception, forward the message |
| `Ctrl+Shift+P`, `Ctrl+Shift+R`, `Ctrl+Shift+1` | Go to Proxy, Repeater, Intruder |
| `Ctrl+=`, `Ctrl+-` | Next tab, previous tab |
| `Ctrl++`, `Ctrl+_` (macOS: `⌘=`, `⌘-`) | Larger text, smaller text |

On macOS, ⌘ works in place of Ctrl too, except for the tab keys and `Ctrl+Space`. Change the keys, except those
for the text size, in **Settings > User interface > Hotkeys**.

## Themes and start options

Choose light, dark or one of three presets in **Settings > User interface > Display**, or write your own in JSON: see
[docs/themes.md](docs/themes.md).

These environment variables change one start without changing your settings:

| Variable | Example | Sets |
|---|---|---|
| `RUSTSUITE_PORT` | `9090` | The default port of the proxy |
| `RUSTSUITE_SCALE` | `1.5` | The size of the interface |
| `RUSTSUITE_THEME` | `custom:Nord` | The theme |

## Your data

| Where | What it holds |
|---|---|
| `~/.rustsuite` | Settings, the CA certificate with its private key, the agent's keys, MCP servers, skills and subagents, themes and the browser |
| A `.rsuite` project file | All traffic of the project, passwords included, its findings, its chats with the agent and what the agent did |

Keep both private.

## Development

```sh
./test.sh                                              # all tests; ./test.sh -p rustsuite-core for one crate
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

| Folder | Holds |
|---|---|
| `crates/rustsuite-core` | All logic, without any interface |
| `crates/rustsuite-ui` | Shared widgets, themes and the message editor |
| `crates/tools/*` | One crate for each tool's interface |
| `crates/rustsuite` | The app: windows, settings, project files |

## Licence and credit

RustSuite is released under [AGPL-3.0](LICENSE). It is a rewrite in Rust of
[Open Suite](https://github.com/open-web-security/open-suite) by Scott Sturrock and its contributors, reduced to
Proxy, Repeater, Intruder and Target, with the AI Agent, MCP, Scanner and Issue added. The crawler and the passive and active
scan rules are ported from [ZAP](https://github.com/zaproxy/zaproxy). [NOTICE.md](NOTICE.md) lists the changes and the sources.
It is not affiliated with ZAP, the Rust Foundation, the Rust project or PortSwigger, the maker of Burp Suite.

The logo is an R with an arrow cut clean through it: a request comes in, passes through your hands, and goes on.
