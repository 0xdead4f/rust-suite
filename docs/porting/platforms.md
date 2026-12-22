# Platforms: macOS, Linux and Windows

RustSuite runs first-class on macOS (Apple Silicon), Linux (x86_64) and Windows (x86_64). Until
now it has been built and tested on macOS only. This note records the per-platform decisions,
the verified fix list, the CI workflow, and the work packages for the fix phase.

**Names.** The rename to RustSuite has landed: the `rustsuite-*` crates, `~/.rustsuite`,
`RUSTSUITE_*`, `http://rustsuite/`. File:line references were taken before it and still hold
after it apart from the path prefix.

**Line numbers.** File:line references are from the audit snapshot (2026-12-06). Other agents
were still finishing crates/rustsuite at the time.

**Audit result.** 67 findings were verified: 6 blockers, 23 major and 38 minor. Seven claims
were rejected (listed at the end of section 2), and two items still need confirming on the
runners.

The backend the decisions rest on is gpui-kit 0.12.0 with default features, which is gpui-pre
0.3.15 (not gpui-fast). GPUI sources are cited relative to
`~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/`.

**Linux** (gpui-pre-linux):
- Uses Wayland when `WAYLAND_DISPLAY` is set, X11 otherwise.
- Renders through gpui-pre-wgpu, with Vulkan or a GL fallback.
- Lays out text with cosmic-text. `.SystemUIFont` resolves to "IBM Plex Sans", then to GPUI's
  fallback stack (Ubuntu, Adwaita Sans, Cantarell, Noto Sans, DejaVu Sans;
  gpui-pre text_system.rs:262-276).

**Windows** (gpui-pre-windows):
- Builds on windows 0.62 and DirectX 11.
- Embeds a PerMonitorV2 manifest through the `windows-manifest` feature.
- Release builds compile the HLSL shaders with fxc.exe (build.rs:105-128). Debug builds compile
  them at run time.

**macOS** (gpui-pre-apple, `runtime_shaders`): no Metal toolchain is needed at build time.

**Window decorations.** Windows request Server decorations by default (gpui-pre
platform.rs:1480-1482). What each desktop does with that request:
- **GNOME (Wayland).** Mutter offers no xdg-decoration manager, so the window falls back to
  Client decorations and GPUI draws nothing (gpui-pre-linux wayland/window.rs:292-295,
  2215-2234).
- **X11 without a compositor.** A request for Client decorations is turned into Server
  (x11/window.rs:1876-1878, 1949-1960).

---

## 1. Decisions per area

### 1.1 Title bar and window controls

**macOS: the native title bar on every window.**
- `ui.mergeTitleBar` stays off by default (suite_frame.rs:265).
- *Reason:* Java parity, and macOS conventions.

**Windows: the main window keeps the merged title bar by default** (Client decorations,
`appears_transparent`).
- The three buttons are hit-test areas: `.window_control_area(WindowControlArea::Min | Max |
  Close)`. The empty bar is `WindowControlArea::Drag`.
- The suite adds no click or double-click handling of its own there.
- The other windows keep the native caption.
- *Reason:* with HTMAXBUTTON and HTCAPTION, Windows itself does three things:
  - toggles maximise and restore,
  - shows Snap Layouts on Windows 11,
  - handles a double-click on the bar.

  GPUI's `zoom()` on Windows is SW_MAXIMIZE only (gpui-pre-windows window.rs:947-956), so the
  suite's own handler can never restore the window.

**Linux: every window requests Server decorations.**
- Where the compositor answers with Client decorations (GNOME Wayland), one shared client frame
  from rustsuite-ui draws:
  - the title,
  - close, minimise and maximise (per `window.window_controls()`),
  - a drag area,
  - 5 px resize edges,
  - the window menu on right-click.
- The frame follows `cx.button_layout()` and the tiling state.
- It draws nothing when `window.window_decorations()` is Server.
- The merged main bar is drawn only when the decorations really are Client.
- *Reason:* GNOME is the default desktop of Ubuntu and Fedora. Without a client frame, every
  window there has no title, no close button, and cannot be moved or resized.

**Identity, on all OSes.**
- Every window sets `app_id: Some("rustsuite")`. That is the Wayland app_id and the X11
  WM_CLASS.
- The desktop file is `rustsuite.desktop`, with `StartupWMClass=rustsuite`.
- On Windows, `SetCurrentProcessExplicitAppUserModelID("RustSuite.RustSuite")` is called at
  start.
- *Reason:* a Wayland compositor matches windows to their .desktop file by app_id. That match
  drives the icon, the dock, pinning and startup notification.

### 1.2 Menus

**Decision.** In-window menus on all three OSes: the menu strip, or the menus merged into the
title bar off macOS.
- macOS also gets the native application menu with About, Settings and Quit only
  (hotkeys.rs:66-87).
- F10 opens the first menu on every OS.
- There is no global menu bar on Linux.

**Reason.**
- One code path, and Java parity: Swing's in-window JMenuBar, and F10 in the Metal look and feel.
- GPUI has no Linux global-menu support.
- The macOS app menu covers what macOS users look for there.

### 1.3 Shortcuts

**Decision.**
- Bindings and test keystrokes use `secondary-`, which means cmd on macOS and ctrl elsewhere
  (gpui-pre keystroke.rs:158-164). They never use `cmd-` for something meant as "ctrl elsewhere".
- Off macOS, the platform key (the Win key, Super) is never a RustSuite modifier. User hotkeys
  take `meta` from `modifiers.platform` on macOS only.
- `cmd-,` and `cmd-q` stay macOS-only (hotkeys.rs:50-62).

**Reason.** GPUI's `cmd`/`platform` is the platform key on every OS (keystroke.rs:506-510): Win
on Windows and Super on Linux, both of which the desktops reserve.

### 1.4 Fonts

**Decision.**
- Keep the theme's `.SystemUIFont` and gpui-component's installed-monospace probe
  (theme/mono_font.rs). Bundle no fonts.
- On Linux, take the size (and the family, when it is installed) from GNOME's `font-name` at
  96 dpi:
  - On X11, do not multiply by `text-scaling-factor`. GNOME already folds it into Xft.dpi, which
    GPUI applies as the window scale (gpui-pre-linux x11/client.rs:629).
  - On Wayland, apply `cx.text_scale_factor()` (from the settings portal) once, and follow
    `on_text_scale_factor_change`.
- Tests pin the size with `RUSTSUITE_FONT_SIZE=11`.

**Reason.**
- Each OS's own UI font (SF, Segoe UI, the desktop's sans) is what users expect. It matches
  Java's system look-and-feel fonts.
- Embedding fonts adds megabytes and licences for no gain.
- Applying the factor twice makes text 1.25-1.5 times too large for GNOME users with Large Text.

### 1.5 File dialogs

**Decision.**
- Keep the in-app FileChooser on all three OSes: it is what the spec describes, and what Java's
  JFileChooser did.
- Open it as `WindowKind::Dialog`, modal to its parent. On each OS that means:
  - Windows disables the owner.
  - X11 sets `WM_TRANSIENT_FOR` and the dialog type.
  - Wayland sets the parent and xdg_dialog modal.
- Windows drive roots come from `GetLogicalDrives`.

**Reason.**
- GPUI's native prompts need the xdg-desktop-portal FileChooser on Linux. That portal is
  missing on minimal desktops and window managers.
- Native prompts would also change behaviour that the tests cover.
- A Dialog window keeps Java's APPLICATION_MODAL (FileChooser.java:91). It also drops the extra
  taskbar button that Normal windows get on Windows (WS_EX_APPWINDOW).

### 1.6 Data folder per OS

**Decision.** `home_dir()/.rustsuite` on all three OSes, as PORTING.md fixes it:
- macOS: `/Users/<u>/.rustsuite`
- Linux: `/home/<u>/.rustsuite`
- Windows: `C:\Users\<u>\.rustsuite`

Rules that go with it:
- On macOS and Linux it is set to 0700 at every start.
- On Windows the profile's inherited ACL (the user, SYSTEM, Administrators) is kept.
- Texts show the real path (`Main::home().display()`), not "~".
- Tests isolate it by setting both HOME and USERPROFILE.

**Reason.**
- One documented location that matches Java and the migration. XDG, AppData or Application
  Support would split the docs and the migration three ways for no user benefit.
- `std::env::home_dir` reads HOME on unix and USERPROFILE on Windows (it ignores HOME there),
  hence both variables in tests.
- The folder holds the CA key, tokens and passwords, so it must not be world-readable under the
  default umask 022.

**Consequences.**
- Snap and Flatpak browsers cannot read hidden folders in the home directory, nor the host's
  /tmp.
- So the testing browser must not be a snap (fix m5).

### 1.7 Atomic saves

**Decision.** One helper, `os::replace_file(tmp, target)`:
1. Write a sibling temporary file in the same folder.
2. `sync_all` it.
3. `std::fs::rename` it onto the target.

Around it:
- On Windows, retry for about 1 s (10 x 100 ms) on ERROR_ACCESS_DENIED (5) and
  ERROR_SHARING_VIOLATION (32). `remove_file` and `remove_dir_all` get the same retry.
- An open file (the live project store) is never deleted before its replacement exists. Rename
  it aside, bind the new file, then delete the old one; on any error, rename it back.
- A failed settings write keeps the change in memory and logs it.

**Reason.**
- rename replaces atomically on APFS, ext4 and NTFS.
- On Windows, antivirus, the Search indexer and sync clients briefly open files without
  FILE_SHARE_DELETE. rename and remove then fail for a moment; Git for Windows, Cargo and
  VS Code all retry for this reason.
- FAT32, exFAT and many SMB shares have no POSIX delete. Deleting an open file there leaves it
  delete-pending under its old name.

### 1.8 Key storage

**Decision.** Secrets stay in files in the data folder, protected by OS permissions:
- what is kept there:
  - the CA (`ca.p12`),
  - the settings secrets `socks.password` and `auth.platform.rows`.
- On unix: 0600 files in a 0700 folder.
- On Windows: an owner-only ACL set by
  `%SystemRoot%\System32\icacls.exe <file> /inheritance:r /grant:r *<SID>:F`, where the SID
  is the current user's, so no user-name lookup is needed. OWNER RIGHTS (S-1-3-4) would shut the
  user out of a file an elevated run made, which the Administrators group owns. It runs without a
  console window, and failures are logged.
- No OS keychain.

**Reason.**
- Java parity: CertificateAuthority.java:229-245.
- The CA has to be exportable as a file anyway.
- The Secret Service is missing on headless and minimal Linux desktops.
- Keychain or DPAPI would add per-OS failure modes and crates, while the threat that remains
  (malware running as the same user) can read them anyway.

### 1.9 Processes and signals

**Starting children.**
- Every child process is made through `os::command()`. On Windows it sets
  `creation_flags(CREATE_NO_WINDOW)` (0x0800_0000).
- stdin is null unless a lifeline pipe is needed.
- System tools are run by their full path.
- System state is polled in-process (sysinfo, /proc), never by spawning `tasklist` or `ps` on a
  timer.

**Long-lived children** (the testing browser):
- Unix: `CommandExt::process_group(0)`. Stop with SIGINT or SIGTERM to the group, then SIGKILL.
- Windows: a Job Object with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE. Stop gracefully where the child
  supports it, then call TerminateJobObject.
- Crash safety:
  - On Windows, the job.
  - On unix, the existing lifeline: the /bin/sh watchdog reading a pipe that dies with the app.

**The app's own exit.**
- Unix: quit cleanly on SIGTERM, SIGHUP and SIGINT. tokio's `signal` feature waits for them
  (signal-hook-registry is already in Cargo.lock) and hands them to the UI thread, which calls
  `cx.quit()` so `on_app_quit` runs.
- Windows: GPUI already answers WM_QUERYENDSESSION and WM_ENDSESSION (gpui-pre-windows
  platform.rs:1237-1238).

**Console subsystem.**
- Windows release builds only:
  `#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]`.

**Reason.**
- A GUI-subsystem parent that starts a console program without CREATE_NO_WINDOW gets a console
  window opened for that child.
- Spawning tools on a timer is slow on every OS.
- Process groups and job objects are the only ways to reach grandchildren.
- GPUI's Linux backend installs no signal handlers. A logout or `kill` today skips the shutdown
  hooks: stores are not closed, and temporary files are left.
- Debug builds keep a console for eprintln diagnostics.

### 1.10 OS root store for TLS

**Decision.** Everything that verifies a server uses the OS store, loaded through
rustls-native-certs. That covers:
- upstream verification when `tls.verifyUpstream` is on,
- downloads.

The OS store means:
- macOS: the Keychain.
- Windows: the CurrentUser and LocalMachine ROOT stores.
- Linux: the distro bundle, plus `SSL_CERT_FILE` and `SSL_CERT_DIR`.

Around it:
- Fall back to webpki-roots only when the OS store yields no certificate.
- Log the number of roots loaded, and every load error, once.
- On Windows, when a chain fails with an unknown issuer, check it again with
  `CertGetCertificateChain` + `CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL)`. That
  call fetches roots that Windows installs on demand.
- Downloads honour the suite's upstream proxy settings, and `HTTPS_PROXY`/`NO_PROXY`.

**Reason.**
- Corporate TLS-inspection roots live only in the OS store.
- Windows ships a partial ROOT store and adds roots on first use. A snapshot of the store
  therefore lacks roots that any browser on that machine would accept.

### 1.11 CA install guidance texts per OS

**Decision.**
- The proxy help (frame/help.rs) and the start page (start_page.rs) show the steps for the OS
  RustSuite runs on.
- The proxy serves the CA as DER (`rustsuite-ca.der`, as today) and as PEM (`rustsuite-ca.pem`).
- The texts say that the testing browser already trusts the CA: it is started with
  `--ignore-certificate-errors-spki-list` (certificate_authority.rs:206-209).

**macOS**

1. Download `rustsuite-ca.der` from `http://rustsuite/` and open it. Keychain Access adds it to
   the login keychain.
2. Double-click "RustSuite CA" and open **Trust**.
3. Set **When using this certificate** to **Always Trust**, then close the window. macOS asks for
   your password.

Safari and Chrome use this trust. Firefox keeps its own list: go to **Settings > Privacy &
Security > Certificates > View Certificates > Authorities > Import**, then tick **Trust this CA
to identify websites**.

**Windows**

1. Download `rustsuite-ca.der` from `http://rustsuite/` and open it.
2. Click **Install Certificate** and choose **Current User**.
3. Choose **Place all certificates in the following store > Browse > Trusted Root Certification
   Authorities**.
4. Confirm the security warning.

Edge and Chrome use this store. From a terminal, the same is
`certutil -user -addstore Root rustsuite-ca.der`. For Firefox, import the file under **Settings
> Privacy & Security > Certificates > View Certificates > Authorities**, or set
`security.enterprise_roots.enabled` to true.

**Linux**

- **Chrome and Chromium** read their own NSS database. Import `rustsuite-ca.der` as a trusted
  authority under **Settings > Privacy and security > Security > Manage certificates**, or run:
  `certutil -d sql:$HOME/.pki/nssdb -A -t "C,," -n RustSuite -i rustsuite-ca.der`
  (from libnss3-tools or nss-tools).
- **Firefox:** **Settings > Privacy & Security > Certificates > View Certificates > Authorities >
  Import**, then tick **Trust this CA to identify websites**.
- **Snap and Flatpak browsers** keep their own databases. Import the file through the browser's
  own settings.
- **Command-line tools:**
  - Debian/Ubuntu: `sudo cp rustsuite-ca.pem /usr/local/share/ca-certificates/rustsuite-ca.crt
    && sudo update-ca-certificates`
  - Fedora/RHEL: `sudo cp rustsuite-ca.pem /etc/pki/ca-trust/source/anchors/ && sudo
    update-ca-trust`
  - Arch/openSUSE: `sudo trust anchor rustsuite-ca.pem`

**Reason.**
- Today's text (help.rs:22-31) describes Firefox's dialog on every OS.
- Each OS's browsers trust a different store.
- `update-ca-certificates` only takes PEM files named `.crt`.

### 1.12 Build dependencies

**macOS**
- Xcode Command Line Tools (clang, the SDK). No Metal toolchain is needed: shaders compile at
  run time.
- The system perl, for the vendored OpenSSL.

**Linux build**

| Distribution | Packages |
|---|---|
| Debian/Ubuntu | `build-essential pkg-config perl libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libwayland-dev libfontconfig-dev libfreetype-dev zlib1g-dev` |
| Fedora | `gcc pkgconf-pkg-config perl perl-FindBin perl-IPC-Cmd perl-File-Compare perl-File-Copy libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel libX11-devel wayland-devel fontconfig-devel freetype-devel zlib-devel` |
| Arch | `base-devel pkgconf perl libxkbcommon libxkbcommon-x11 libxcb libx11 wayland fontconfig freetype2 zlib` |

**Linux runtime**
- libxkbcommon0, libxkbcommon-x11-0, libxcb1, libwayland-client0, libfontconfig1, libfreetype6
  and zlib1g.
- A graphics driver, one of:
  - a Vulkan driver (libvulkan1 + mesa-vulkan-drivers), or
  - EGL/GLES (libegl1, Mesa), for wgpu's GL fallback.
- An X11 or Wayland session.
- python3, but only for the X11 browser-icon helper until m8 is done.

**Windows**
- Visual Studio 2022 Build Tools with "Desktop development with C++": MSVC v143 and a Windows
  10/11 SDK. The SDK's fxc.exe compiles the shaders in release builds; `GPUI_FXC_PATH` overrides
  where it is found.
- A Windows perl (Strawberry Perl), with `OPENSSL_SRC_PERL` pointing at it. Git Bash's MSYS perl
  cannot configure OpenSSL (packaging.md:63-67).
- Git for Windows, for the bash scripts.
- `+crt-static`, set in .cargo/config.toml, takes the VC++ runtime off the users' list of
  requirements.

**Reason.** Each item is something the dependency tree in Cargo.lock links or runs:
- the Linux display and font crates: xkbcommon, x11rb/xcb, wayland-sys,
  yeslogic-fontconfig-sys, freetype-sys and libz-sys,
- openssl-src,
- gpui-pre-windows' build.rs.

### 1.13 Scripts on Windows

**Decision.**
- The bash scripts stay. They run in Git Bash on the Windows runner, as windows-app.yml already
  does.
- Nothing is duplicated in PowerShell.
- What developers run day to day is plain cargo, documented per OS in packaging.md: build, test
  (with test.sh's variables) and clippy.
- CI sets test.sh's environment directly (section 4).

**Reason.**
- One implementation per task.
- Git for Windows is required anyway.
- The cargo commands are the same on every OS.

### 1.14 Packaging per OS

**macOS**
- `RustSuite.app` in a .dmg, arm64. x86_64 only if asked for.
- Signed with a Developer ID, with the hardened runtime, and notarized.

**Linux**
- One AppImage per architecture. x86_64 now; arm64 needs an arm64 runner and the arm64
  Chromium assets.
- Built on ubuntu-22.04, so the glibc floor is 2.35. packaging.md:132-134 records this as a
  deliberate choice; a manylinux_2_28 container lowers the floor if users need it.
- `rustsuite.desktop` has `StartupWMClass=rustsuite`, `Icon=rustsuite`, and a quoted `Exec`
  with `%f`.
- install-desktop.sh runs on Linux only.

**Windows**
- A zip holding:
  - `rustsuite.exe`: GUI subsystem, `+crt-static`, the icon, VERSIONINFO, and the PerMonitorV2
    manifest GPUI embeds.
- Authenticode-signed when a certificate is available. SmartScreen and antivirus treat unsigned
  security tools harshly.

**All OSes**
- Logs and downloads go to the data folder, never into the package. The package is
  read-only after signing, inside the AppImage's squashfs, or under Program Files.

**Reason.**
- These are each OS's normal channels for a desktop app.
- Notarization requires every Mach-O to be signed.
- A Wayland dock matches the app through the desktop file.
- The VC++ runtime is not part of a clean Windows install.

---

## 2. Verified fix list

Severity: blocker, major or minor. Platform: linux, windows, both (linux and windows), or all.

Each entry gives the place, the problem with its evidence, and the fix. Blockers come first.

### Blockers

**B1** · blocker · windows · `crates/tools/proxy/tests/web_sockets_panel_test.rs:11, 173-174`
- **Problem.** `std::os::unix::net::UnixStream` is imported and used ungated, so
  `cargo test --workspace` does not compile on Windows. Every Windows test run fails before it
  starts.
- **Fix.** Add a `socket_pair()` helper to the test: `TcpListener::bind("127.0.0.1:0")`, then
  connect and accept.

**B2** · blocker · linux · `crates/rustsuite-ui/src/windows.rs:40-46`,
`crates/rustsuite-ui/src/file_chooser.rs:116-125`, `crates/rustsuite-ui/src/settings_dialog.rs`,
`crates/tools/intruder/src/results_window.rs:1440-1462`,
`crates/rustsuite/src/frame/suite_frame.rs:1118-1120` (when `ui.mergeTitleBar` is off)
- **Problem.** These windows request Server decorations. On GNOME Wayland there is no decoration
  manager, so GPUI falls back to Client decorations and draws nothing (gpui-pre-linux
  wayland/window.rs:292-295, 2215-2234). The windows have no title and no close button, and
  cannot be moved or resized.
- **Affected windows.** The startup dialog, Settings, the file chooser, Intruder results and the
  failure box. The main window too, while unmerged.
- **Fix.** A shared client frame in rustsuite-ui (new `client_frame.rs`) wraps every window's
  root. When `window.window_decorations()` is `Decorations::Client { tiling }`, it draws:
  - a bar with the title, and close plus minimise/maximise per `window.window_controls()`,
  - a drag area (`WindowControlArea::Drag` / `start_window_move`),
  - the window menu on right-click (`show_window_menu`),
  - the resize edges of title_bar.rs:168-193 (none on tiled edges),
  - a 1 px border.

  For Server decorations it draws nothing. Gate it with `cfg(target_os = "linux")`.

**B3** · blocker · windows · `crates/rustsuite-core/src/proxy/certificate_authority.rs:350-366`
- **Problem.** crates/rustsuite/src/main.rs:6 made the program GUI-subsystem. Any console program
  it starts without CREATE_NO_WINDOW now gets a console window of its own: icacls
  (certificate_authority.rs:350-366) flashes one on every CA save.
- **Fix.** Start every child through `os::command()`.

**B4** · blocker · windows · `crates/rustsuite-core/src/ui/state_io.rs:281-308`
- **Where.** `remove_file` at 284; reached from `save_with` (248-253) and the compaction on open
  (466-473).
- **Problem.** Compaction deletes the live project file, then creates a new one at the same path
  while the old store still has it open. NTFS frees the name at once (POSIX delete). FAT32 and
  exFAT (USB drives) and many SMB shares do not:
  1. The old file stays delete-pending.
  2. Creating the new file fails, and `let _ =` ignores the failure.
  3. When the old store closes, Windows deletes the file, and the project is gone.
- **Fix.** Never delete first:
  1. Rename the live file to `<name>.old`. Renaming a file held open with FILE_SHARE_DELETE works
     on all of these file systems.
  2. Create and fill the new store, and `use_store` it.
  3. Remove `.old` through the retrying remove.
  4. On any error, drop the new store and rename `.old` back.

  Add a test with the store held open.

**B5** · blocker · windows · `.cargo/config.toml`
- **Problem.** An MSVC build links the C runtime dynamically, so `rustsuite.exe` needs
  `VCRUNTIME140.dll`. A clean Windows install does not have it, and the program will not start.
  The runner has the DLL, so windows-app.yml's end-to-end test cannot catch this, and
  package-windows.sh neither bundles nor checks it.
- **Fix.** Add:
  ```toml
  [target.x86_64-pc-windows-msvc]
  rustflags = ["-C", "target-feature=+crt-static"]
  ```
  openssl-src's static build compiles with `/MT /Zl` (Configurations/10-main.conf:1573-1593), so
  it links with either C runtime.

### Major

**M1** · major · windows · `crates/rustsuite/src/frame/title_bar.rs:49-68, 103-107`
- **Problem.** The maximise button and a double-click on the bar call `zoom_window()`. On Windows
  that is SW_MAXIMIZE only (gpui-pre-windows window.rs:947-956). A maximised main window cannot
  be restored from its bar, and Snap Layouts never appear.
- **Fix.**
  - On Windows, give the buttons `window_control_area(Min/Max/Close)`, and drop the suite's own
    click and double-click handling there. GPUI answers HTMINBUTTON, HTMAXBUTTON and HTCLOSE,
    and the OS toggles maximise and restore.
  - Close still reaches `confirm_exit` through `on_window_should_close`.
  - Keep the click handlers on Linux, where zoom toggles.

**M2** · major · linux · `crates/rustsuite/src/frame/suite_frame.rs:904-918, 1118-1120`
- **Problem.** When merged, which is the default off macOS, the frame requests Client
  decorations and always draws its own bar. On X11 without a compositor, GPUI falls back to
  Server (x11/window.rs:1876-1878), and the window manager adds its own title bar. The result is
  two title bars with two sets of buttons.
- **Fix.** Decide at render time:
  `own_bar = merged && (!cfg!(target_os = "linux") || matches!(window.window_decorations(),
  Decorations::Client { .. }))`. Otherwise show the menu strip.

**M3** · major · linux · `crates/rustsuite-ui/src/windows.rs:40-46`,
`crates/rustsuite/src/frame/suite_frame.rs:1107-1126`,
`crates/rustsuite-ui/src/file_chooser.rs:116-125`, `icon/rustsuite.desktop`,
`package-appimage.sh` (desktop entry)
- **Problem.** No window sets `app_id`, and the desktop files have no `StartupWMClass`. As a
  result:
  - Wayland docks show a generic icon and cannot pin the app.
  - Startup notification never completes.
  - X11 WM_CLASS is GPUI's default.
- **Fix.**
  - Add `pub const APP_ID: &str = "rustsuite"` to rustsuite-ui.
  - Set `app_id: Some(APP_ID.into())` in every WindowOptions.
  - Desktop file: `rustsuite.desktop`, with `StartupWMClass=rustsuite` and `Icon=rustsuite`.

**M4** · major · both · the `"cmd-a"` keystrokes in tests:
`crates/rustsuite/tests/project_flows_test.rs:262`,
`crates/rustsuite/tests/project_startup_dialog_test.rs:100`,
`crates/tools/intruder/tests/rule_dialog_test.rs:82`,
`crates/tools/intruder/tests/generators_test.rs:64`,
`crates/tools/repeater/tests/repeater_test.rs:296, 351`
- **Problem.** Off macOS, select-all is bound to ctrl-a (gpui-base input/base/state.rs:286-289).
  These tests type Super-A or Win-A instead, and fail on Linux and Windows.
- **Fix.** Use `"secondary-a"`, as tools/proxy/tests/common/mod.rs:98 already does.

**M5** · major · both · `crates/rustsuite-ui/src/file_chooser.rs:120`
- **Problem.** The chooser opens as `PopUp` or `Normal`, so it is not modal to its parent. Java
  made it APPLICATION_MODAL. The window can also fall behind the main window on Linux, and it gets
  a taskbar button of its own on Windows.
- **Fix.** Use `WindowKind::Dialog` (gpui-pre platform.rs:2934-2963). The other "dialogs" are
  in-window overlays and need nothing.

**M6** · major · linux · `crates/rustsuite-core/src/ui/theme.rs:25-28`,
`crates/rustsuite-core/src/ui/ui_scale.rs:16-35`, `crates/rustsuite-core/src/ui/main.rs:63-82`
- **Problem.** GPUI takes the X11 scale only from Xft.dpi (x11/client.rs:2629-2648). Without
  Xft.dpi, which is most setups other than GNOME and KDE, it uses 1.0, and a HiDPI screen gets a
  tiny UI. The suite's "Scale factor" multiplies only the font size, so icons, bars and fixed
  sizes stay small. Java scaled the whole UI on Linux (UiScale.java:8-13, 170).
- **Fix.** In `before_ui`, before the application starts, when all of these hold:
  - the session is X11 (`DISPLAY` set, `WAYLAND_DISPLAY` unset),
  - the user has chosen a scale,
  - `GPUI_X11_SCALE_FACTOR` is not already set,

  set `GPUI_X11_SCALE_FACTOR` to `UiScale::desired()`, and stop multiplying the font size by it.

**M7** · major · windows
- **Where.**
  - `crates/rustsuite-core/src/core/settings.rs:275-306` (rename at 299)
  - `crates/rustsuite-core/src/ui/state_io.rs:811-819`
  - `crates/rustsuite-core/src/proxy/certificate_authority.rs:431-442`
  - `crates/rustsuite-core/src/ui/custom_theme.rs:488-498`
  - `crates/rustsuite-core/src/proxy/browser_installer.rs`
  - `crates/rustsuite-core/src/core/migration.rs`
- **Problem.** These sites use plain `rename` and `remove`, which fail with errors 5 or 32 while
  antivirus or the indexer holds the file.
  - Settings writes on every change (95-106) and silently drops the change when the write fails,
    so settings changes are lost at random.
  - Saves of the CA and themes fail.
- **Fix.**
  - Route them all through `os::replace_file` and `os::remove_*` (1.7).
  - Settings keeps the in-memory value, and logs when the write finally fails.

**M8** · major · all · `crates/rustsuite/src/project/suite_frame.rs:178-215`,
`crates/rustsuite-core/src/core/project_store.rs:197-199, 253`
- **Problem.** A case-only rename (demo to Demo) is refused on macOS and Windows, because
  `target.exists()` is true on case-insensitive volumes.
- **Fix.** Treat a target equal to the current name, ignoring case (or `same_file`), as a case-only
    rename, and allow it.

**M11** · major · linux (and macOS) · `crates/rustsuite-core/src/ui/main.rs:63-97`
- **Problem.** The data folder is created with the default umask, as 0755. Other local users can
  then read:
  - settings.json, with `socks.password` (network_config.rs:60) and `auth.platform.rows`
    (platform_auth.rs:90),
  - recorded traffic.

  Only ca.p12 is 0600.
- **Fix.** Make the folder 0700 (`os::private_dir`) in `before_ui` at every start. On Windows,
  do nothing.

**M12** · major · all · `crates/rustsuite-core/src/ui/state_io.rs:98`
- **Problem.** `NEVER_IN_A_PROJECT` holds only `"ext."` (StateIO.java:492). Project files
  therefore carry machine paths:
  - the temporary folder,
  - `browser.dataFolder` and `browser.logFolder`,
  - `intruder.lists.dir`.

  A project opened on another machine or OS (C:\ paths on Linux) then points them at folders that
  do not exist.
- **Fix.** Add `temp.`, `browser.dataFolder`, `browser.logFolder` and `intruder.lists.dir`.

**M13** · major · windows · `crates/rustsuite-core/src/ui/help_actions.rs:213-240` (UI in
`crates/rustsuite/src/frame/help.rs:118-156`)
- **Problem.** "Clean from computer" removes every setting, then deletes the folder and stops at
  the first error. While RustSuite runs, Windows refuses to delete the files it holds open: the
  traffic stores, errors.log, and the project on non-NTFS volumes. The wipe stops half-way, with
  the settings already gone.
- **Fix.**
  1. Close the traffic stores and the project first.
  2. Delete with the retrying remove, and continue past failures.
  3. Report the leftover paths, and delete them at exit.

**M14** · major · windows · `crates/rustsuite-core/src/ui/file_chooser.rs:580-586` (from
`crates/rustsuite-ui/src/file_chooser.rs:335`)
- **Problem.** Probing A: through Z: with `exists()` blocks for seconds on every disconnected
  network drive, so the chooser freezes while it lists the roots.
- **Fix.** Use `GetLogicalDrives()` (windows-sys `Win32_Storage_FileSystem`).

**M16** · major · windows
- **Where.**
  - `crates/rustsuite/tests/app_main_test.rs:32`
- **Problem.** These isolate the data folder through HOME only. `home_dir()` ignores HOME on
  Windows, so they use the real profile.
- **Fix.** Set USERPROFILE beside HOME.

**M17** · major · windows
- **Where.**
  - `crates/rustsuite-core/tests/history_context_menu_test.rs:267`
  - `crates/rustsuite-core/tests/export_test.rs:280, 286`
  - `crates/rustsuite-core/src/proxy/embedded_browser.rs:759-764`
- **Problem.** The expectations are Unix strerror texts, such as "No such file or directory (os
  error 2)" and the spawn failure "error=2, ". Raw errno 21 is a different error on Windows.
- **Fix.**
  - Build each expectation from `io::Error` on the running OS, or compare error kinds.
  - Gate the EISDIR (21) cases with `cfg(unix)`.

**M18** · major · all · `crates/rustsuite-core/src/proxy/proxy_server.rs:1229-1237, 1170-1173`,
`crates/rustsuite-core/src/proxy/proxy_listener.rs:86-93`
- **Problem.**
  - "All interfaces" binds 0.0.0.0 only. IPv6 clients cannot connect; Java's `new
    ServerSocket(port, 100)` bound the dual-stack wildcard (ProxyServer.java:218-258).
  - Requests for `http://[::1]:port/` are not treated as local.
  - On Windows, std sets no SO_EXCLUSIVEADDRUSE. Another process of the same user can bind the
    port more specifically and take the traffic.
- **Fix.** One bind helper on socket2 (in Cargo.lock):
  - For "All": `[::]` with `set_only_v6(false)` (Windows defaults to v6-only), falling back to
    0.0.0.0.
  - SO_REUSEADDR on unix only.
  - SO_EXCLUSIVEADDRUSE on Windows, through windows-sys `setsockopt` (socket2 0.6.5 has no
    setter for it).
  - Backlog 100.
  - Accept `::1` and `[::1]` in `is_local_request`.

**M19** · major · linux · `crates/rustsuite-core/src/proxy/embedded_browser.rs:466-482,
498-597`
- **Problem.** Ubuntu 23.10 and later, including 24.04 LTS, restrict unprivileged user
  namespaces through AppArmor. A Chromium that no profile covers then fails with "No usable
  sandbox". The suite detects this, but its advice is generic, and the browser's path varies, so
  no profile can be written once.
- **Fix.**
  - Install the browser at a fixed path, `<data>/browser/chrome-linux/chrome`.
  - When `/proc/sys/kernel/apparmor_restrict_unprivileged_userns` is 1, show the exact steps.
    First, create `/etc/apparmor.d/rustsuite-chromium` with:
    ```
    abi <abi/4.0>,
    include <tunables/global>
    profile rustsuite-chromium @{HOME}/.rustsuite/browser/chrome-linux/chrome flags=(unconfined) {
      userns,
    }
    ```
    Then run `sudo apparmor_parser -r /etc/apparmor.d/rustsuite-chromium`.

**M20** · major · windows · `crates/rustsuite-core/src/core/network_config.rs:857-859` (load
errors discarded), 675-681
- **Problem.** Windows installs many roots only when a chain first needs them. With
  `tls.verifyUpstream` on, sites whose root this machine has never fetched fail verification,
  although every browser on the machine accepts them. Load errors are discarded on every OS.
- **Fix.**
  - On an unknown issuer, check the chain with `CertGetCertificateChain` +
    `CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_SSL)` (windows-sys
    `Win32_Security_Cryptography`).
  - Log the root count and the load errors on all OSes.

**M21** · major · windows · the repository root (no `.gitattributes`), `.github/workflows/ci.yml:30`
- **Problem.** Git for Windows and the Windows runners check out with `core.autocrlf=true`. That
  turns the LF-only goldens in `crates/rustsuite-core/tests/golden` into CRLF. Byte-exact golden
  tests then fail. Goldens that carry deliberate CR bytes (items_plain.xml) must not be converted
  either.
- **Fix.**
  - Add a `.gitattributes` with `* text=auto eol=lf` and
    `crates/rustsuite-core/tests/golden/** -text`.
  - In CI, set `core.autocrlf false` before checkout.

**M23** · major · all · `.github/workflows/ci.yml:24, 44-57`
- **Problem.**
  - CI runs `cargo test` without test.sh's environment: settings held in memory with a file of
    their own, font size 11, and a temporary folder of its own.
  - Clippy runs without `--all-targets`, so `cfg(windows)` and `cfg(unix)` test code is never
    linted on the OS that compiles it.
  - The runner images float.
- **Fix.** The workflow in section 4.

### Minor

**m1** · minor · linux · `crates/rustsuite-core/src/ui/theme.rs:44-58`
- **Problem.**
  - The desktop font comes from `gsettings`, which is GNOME only and a subprocess at every start.
  - Its size is multiplied by `text-scaling-factor`, which GNOME on X11 has already folded into
    Xft.dpi (x11/client.rs:629). Text is scaled twice.
- **Fix.** As in 1.4.

**m2** · minor · linux · `crates/rustsuite/src/frame/title_bar.rs`, plus the new client frame
- **Problem.** The client-drawn bar ignores desktop conventions:
  - tiled edges keep their resize strips and outline,
  - right-click does not open the window menu,
  - the buttons ignore `window_controls()` and `cx.button_layout()`,
  - there is no shadow or inset.
- **Fix.** Follow gpui-component's TitleBar (title_bar.rs:125-128, 352-353, 558), and use
  `set_client_inset`.

**m3** · minor · linux · `crates/rustsuite-ui/src/ui.rs` (fields),
`crates/rustsuite-ui/src/message_editor/mod.rs`
- **Problem.** There is no PRIMARY selection. `write_to_primary` and `read_from_primary` exist
  (gpui-pre app.rs:2025-2036), but nothing calls them.
- **Fix.** Write the selection to PRIMARY when a selection ends, and paste it on middle-click.
  Linux only.

**m4** · minor · linux · `crates/rustsuite-core/src/core/launch.rs:78-87`
- **Problem.** Temporary files (exports) are created 0644 in the shared /tmp.
- **Fix.** `OpenOptionsExt::mode(0o600)`.

**m5** · minor · linux · `crates/rustsuite-core/src/proxy/embedded_browser.rs:27-37`
- **Problem.** On Ubuntu, `/usr/bin/chromium-browser` is a wrapper that runs the snap. Snap
  Chromium cannot use a profile in the hidden data folder.
- **Fix.**
  - Prefer the bundled or downloaded browser, then non-snap browsers.
  - Detect a snap (its path resolves under `/snap/`) and put it last.
  - When a snap is used, keep its profile under `~/snap/chromium/common/rustsuite`.

**m6** · minor · linux · `crates/rustsuite-core/src/proxy/embedded_browser.rs:223-230`
- **Problem.** `--ozone-platform=x11` is always passed. On Wayland without XWayland the browser
  cannot start.
- **Fix.** Pass it only when DISPLAY is set.

**m7** · minor · linux · `crates/rustsuite-core/src/proxy/embedded_browser.rs:300-308`
- **Problem.** Finding a browser runs the `which` program, which minimal distributions lack.
- **Fix.** Search `std::env::split_paths(PATH)` in-process, adding `EXE_SUFFIX`.

**m8** · minor · linux · `crates/rustsuite-core/src/proxy/browser_window_icon.rs:86-100,
105-150`, `crates/rustsuite-core/src/proxy/browser_desktop_entry.rs`
- **Problem.**
  - The browser's window icon is set by a python3 + Xlib helper, spawned every 0.5-1.5 s for as
    long as the browser runs.
  - The desktop entry ignores `XDG_DATA_HOME`.
- **Fix.**
  - Set `_NET_WM_ICON` with x11rb (in Cargo.lock through gpui-pre-linux), on one thread that
    listens for window events. Or keep the helper but stop polling once every window is branded.
  - Write the desktop entry under `$XDG_DATA_HOME/applications`.

**m9** · minor · linux · `docs/porting/packaging.md:63-67`
- **Problem.** The package lists cover Ubuntu CI only. Fedora needs perl-FindBin, perl-IPC-Cmd,
  perl-File-Compare and perl-File-Copy for the vendored OpenSSL.
- **Fix.** Add the lists from 1.12.

**m10** · minor · linux · `package-appimage.sh:38, 42, 98, 102, 116-118`, `install-desktop.sh`,
`icon/rustsuite.desktop`
- **Problem.**
  - The AppImage tool, runtime and output are hard-coded to x86_64.
  - install-desktop.sh runs on every OS.
  - It writes `Exec=$BIN` unquoted, and without `%f`.
- **Fix.**
  - Take the architecture from `uname -m`.
  - Guard install-desktop.sh with `[ "$(uname -s)" = Linux ]`.
  - Write `Exec="<bin>" %f`.

**m11** · minor · linux (and macOS) · `crates/rustsuite/src/app.rs:32-68`
- **Problem.** SIGTERM, SIGHUP and SIGINT end the process without `on_app_quit`: stores are left
  unclosed, and temporary files stay.
- **Fix.** As in 1.9.

**m12** · minor · windows · `crates/rustsuite-ui/src/settings_dialog.rs`,
`crates/tools/intruder/src/results_window.rs:1440-1462`
- **Problem.** When merged, Java gave Settings and Intruder results their own bar too
  (SettingsDialog.java:161-164, ResultsWindow.java:216). The port shows the native caption.
- **Fix.** Use the merged form of the B2 frame for these two windows.

**m13** · minor · windows · gpui-pre-windows util.rs:129-144, window.rs:574, events.rs:1261
- **Problem.** Native captions follow the system's light or dark mode, not the suite's theme.
- **Fix.** Set `DWMWA_USE_IMMERSIVE_DARK_MODE` from the theme, through the window's HWND
  (raw-window-handle 0.6). Apply it when a window opens and when the theme changes, and again
  after system changes (`observe_window_appearance`).

**m14** · minor · windows · `crates/tools/intruder/src/results_window.rs:1448-1454`
- **Problem.** The window is sized to the work area's full height, and the native caption comes
  on top of that, so its bottom edge lands under the taskbar.
- **Fix.** On Windows, subtract the caption height.

**m15** · minor · windows · `crates/rustsuite/src/frame/suite_frame.rs:860, 954`
- **Problem.** The merged window draws a 1 px `#2B2B2B` outline inside the border DWM already
  draws, so the border is doubled.
- **Fix.** Skip the outline on Windows.

**m16** · minor · both
- **Where.**
  - `crates/rustsuite/src/frame/hotkeys.rs:182`
  - `crates/rustsuite/src/settings/hotkeys_page.rs:281`
  - `crates/rustsuite-ui/src/message_editor/menu.rs:172`
  - `crates/tools/proxy/src/history_context_menu.rs:182`
  - `crates/rustsuite-ui/src/row_tree.rs:544`
  - `crates/rustsuite-core/src/ui/hotkeys.rs:402-416`
- **Problem.** `meta` is taken from `modifiers.platform` and treated as Ctrl. Win+K and Super+K
  fire Ctrl+K hotkeys, and Super-click acts as Ctrl-click.
- **Fix.**
  - One helper sets `meta` from `cfg!(target_os = "macos") && m.platform`.
  - row_tree uses `modifiers.secondary()`.

**m17** · minor · windows · gpui-pre-windows build.rs:1-12, 105-128; `docs/porting/packaging.md`
- **Problem.**
  - Release builds need fxc.exe or `GPUI_FXC_PATH`.
  - Debug builds compile the shaders at run time, from the build machine's source path, so a
    debug exe does not run on other machines.
- **Fix.** Document both, and ship release builds only.

**m18** · minor · windows · `crates/rustsuite-core/src/proxy/certificate_authority.rs:350-366`
- **Problem.**
  - `icacls` is called by its bare name.
  - The grant names `%USERNAME%`, which fails for Microsoft and Entra ID accounts.
  - Its output is ignored.
- **Fix.** As in 1.8.

**m20** · minor · windows · `crates/rustsuite-core/src/ui/library_dialog.rs:57-65`
- **Problem.** Reserved device names, and a trailing dot or space, pass these sanitisers. "con"
  saves to the console device, and "name." silently loses its dot.
- **Fix.** Move the reserved-name guard of custom_theme.rs:515-531 to os.rs, add trimming of
  trailing dots and spaces, and apply it after each of these sanitisers.

**m21** · minor · windows (and macOS) · `crates/rustsuite-core/src/ui/recent_projects.rs:65-69`
- **Problem.** The de-duplication of recent projects is case-sensitive, so the same file appears
  twice.
- **Fix.** Compare case-insensitively on Windows and macOS.

**m22** · minor · windows · `crates/rustsuite/src/settings/tool_pages.rs:133`,
`crates/rustsuite-core/src/proxy/browser_flags.rs:104, 108`
- **Problem.** `format!("{home}/.rustsuite/logs")` produces mixed separators on Windows.
- **Fix.** Build the path with `home.join(...)` and show it with `.display()`.

**m23** · minor · windows · `crates/rustsuite-core/src/core/java_text.rs` (`java_date_string`,
from report/text.rs:66-101)
- **Problem.** The time-zone name comes from libc on Linux and macOS. On Windows, dates show
  "GMT+hh:mm".
- **Fix.** Accept it and document it. iana-time-zone, already in Cargo.lock, gives the name if
  wanted.

**m24** · minor · windows · `crates/rustsuite-core/src/proxy/proxy_server.rs:360-368, 378-402`
- **Problem.** Hyper-V, WSL and Docker reserve port ranges, and binding inside one fails with
  WSAEACCES (10013).
  - The alert says another service is using the port.
  - `next_free` tries only 50 ports.
- **Fix.**
  - For error 10013, say the port is reserved by Windows, and show
    `netsh interface ipv4 show excludedportrange protocol=tcp`.
  - Try at least 200 ports.

**m25** · minor · windows · `crates/rustsuite-core/src/proxy/embedded_browser.rs:235-253`
- **Problem.** Edge is missing from the system browser candidates.
- **Fix.** Add `msedge.exe` under `%ProgramFiles(x86)%` and `%ProgramFiles%`
  (`Microsoft\Edge\Application`), after Chrome.

**m26** · minor · windows · `crates/rustsuite-core/src/proxy/embedded_browser.rs:104-118`,
`crates/rustsuite-core/src/proxy/browser_flags.rs`
- **Problem.** `destroy()` is TerminateProcess, so Chromium offers "Restore pages?" on its next
  start.
- **Fix.** Add `--hide-crash-restore-bubble`.

**m27** · minor · windows · `crates/rustsuite-core/src/proxy/embedded_browser.rs:290-296`
- **Problem.** `can_write` checks the read-only attribute, which says nothing about ACLs.
- **Fix.** Use the `writable()` probe (launch.rs:241-254).

**m28** · minor · windows · `crates/rustsuite-core/src/proxy/new_tab_page.rs:216-238`
- **Problem.** The DevTools endpoint is a TCP port that any local process can drive. On unix it
  is a FIFO (168-212).
- **Fix.** Use `--remote-debugging-pipe` with inherited handles, or accept it as Java parity and
  document it.

**m29** · minor · windows · `crates/rustsuite/build.rs`, `crates/rustsuite/src/main.rs`
- **Problem.** There is no VERSIONINFO resource and no AppUserModelID.
- **Fix.**
  - Add VERSIONINFO, from `CARGO_PKG_VERSION`, to the .rc that build.rs writes.
  - Call `SetCurrentProcessExplicitAppUserModelID` at start.

**m30** · minor · windows · `test.sh`, `build.sh`, `run.sh`, `docs/porting/packaging.md`
- **Problem.** The day-to-day scripts are bash only.
- **Fix.** Document the cargo commands, and test.sh's variables in PowerShell form (1.13).

**m32** · minor · all · `crates/rustsuite/src/frame/hotkeys.rs:50-62`,
`crates/rustsuite/src/frame/menus.rs`
- **Problem.** F10 does not open the menus, as it did in Java's Metal look and feel.
- **Fix.** Bind `f10` to an action the menu strip handles.

**m33** · minor · windows · `crates/rustsuite-core/src/proxy/local_addresses.rs:43-47, 97-118`
- **Problem.**
  - sysinfo cannot tell whether an adapter is up, so down adapters are listed.
  - IPv6 zones are given by friendly name ("%Ethernet 2"), which Windows cannot bind.
- **Fix.** Use `GetAdaptersAddresses` (OperStatus, scope index), or leave out link-local
  addresses on Windows.

**m34** · minor · all · `crates/rustsuite/src/frame/help.rs:22-31`,
`crates/rustsuite-core/src/proxy/start_page.rs:103`,
`crates/rustsuite-core/src/proxy/proxy_server.rs:1205-1227`
- **Problem.** The guidance is Firefox-flavoured on every OS, and the CA is served as DER only.
- **Fix.** The texts of 1.11, and a PEM endpoint.

**m35** · minor · all · `crates/rustsuite-core/src/core/http2_client.rs` (`download_client`)
- **Problem.** Downloads use the OS store with no fallback, and no proxy.
- **Fix.** As in 1.10.

**m36** · minor · windows · `crates/tools/proxy/src/listener_dialog.rs:191`
- **Problem.** "All interfaces" triggers the Windows Defender Firewall prompt (and the macOS
  application firewall, when it is on), with no word from the suite.
- **Fix.** Add one line of explanation when "All interfaces" is chosen.

**m37** · minor · windows · `crates/rustsuite/src/settings/interface_pages.rs:560-608`
- **Problem.** On Windows, GPUI follows the per-monitor DPI. The "Scale factor" setting only
  enlarges text, but its wording promises the whole interface.
- **Fix.** Reword it as text size on Windows.

### To confirm on the runners

These two are not counted as findings.

- **Socket time-outs on Windows.** `crates/rustsuite-core/src/core/http_client.rs` relies on two
  behaviours:
  - 887-912: reads polled with a 250 ms `SO_RCVTIMEO`. Winsock documents the socket state as
    indeterminate after a receive time-out.
  - 1465-1484: `close()` calls `shutdown(Both)` to wake a blocked reader.

  Add a test (in network-tls) that reads through a deadline and closes from another thread, and
  run it on all three runners.
- **Pixel geometry.** Tests that assert pixel geometry use each OS's UI font: on Linux,
  `.SystemUIFont` goes through GPUI's fallback stack. The first Linux and Windows runs will show
  whether any test depends on macOS metrics.

### Rejected claims (7)

1. **"Modal dialogs open as top-level windows."** They are in-window overlays (OptionDialog,
   `ui::message_dialog`; e.g. help.rs:54, 124). Only the FileChooser is a window (M5).
2. **"windows_subsystem is missing" (U5/J2).** It is present at crates/rustsuite/src/main.rs:6.
3. **"close_store is never called" (J18).** It runs at quit (app.rs:58-65, 139-146). What remains is signals, under m11.
5. **Evidence cited from gpui-fast-platform.** The build uses gpui-pre 0.3.15. Every claim was
   re-checked against gpui-pre and kept or dropped on that basis.
6. **"AppImage glibc floor."** A recorded, deliberate decision (packaging.md:132-134), kept in
   1.14.
7. **"publish.sh repository and asset names."** That belongs to the rename pass, and is not a
   platform defect.

**Merged duplicates.**
- The console flashes from icacls are B3.
- The "macOS unaffected" framing of the project-path findings was corrected to "all".

---

## 4. CI workflow

The full `.github/workflows/ci.yml` follows. It assumes:
- **Package names are today's.** Use `-p rustsuite` once the rename has landed.
- **`.gitattributes` comes from ci-tests.** The `core.autocrlf` step covers the runner either way.
- **`--all-targets` may surface warnings.** Clippy with `--all-targets` may report warnings in
  test code that the macOS-only gate never linted; ci-tests fixes them.

```yaml
# Build, test and lint RustSuite on the three platforms it ships on: macOS
# (Apple Silicon), Linux (x86_64) and Windows (x86_64). Plain cargo, as every
# contributor runs it; the toolchain is the one rust-toolchain.toml pins.

name: CI

on:
  push:
    branches: [main]
  pull_request:

permissions:
  contents: read

concurrency:
  group: ci-${{ github.ref }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' }}

env:
  CARGO_TERM_COLOR: always
  CARGO_INCREMENTAL: "0"
  RUST_BACKTRACE: "1"

jobs:
  check:
    name: ${{ matrix.name }}
    strategy:
      fail-fast: false
      matrix:
        include:
          - name: macOS arm64
            os: macos-15
          - name: Linux x86_64
            os: ubuntu-24.04
          - name: Windows x86_64
            os: windows-2022
    runs-on: ${{ matrix.os }}
    timeout-minutes: 120
    defaults:
      run:
        shell: bash
    steps:
      # Windows runners convert line endings on checkout (core.autocrlf=true),
      # which breaks the byte-exact golden files; .gitattributes pins them too.
      - name: Keep line endings as committed
        run: git config --global core.autocrlf false

      - uses: actions/checkout@v5

      - name: Rust toolchain (rust-toolchain.toml)
        run: rustup toolchain install

      - uses: Swatinem/rust-cache@v2

      # The keyboard, X11/Wayland connection, fontconfig and FreeType libraries
      # the interface links against; perl for the vendored OpenSSL; Xvfb for any
      # test that reaches for a display.
      - name: System packages (Linux)
        if: runner.os == 'Linux'
        run: |
          sudo apt-get update
          sudo apt-get install -y --no-install-recommends \
            build-essential pkg-config perl xvfb \
            libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev \
            libwayland-dev libfontconfig-dev libfreetype-dev zlib1g-dev

      # The vendored OpenSSL must be configured by a Windows perl; this job's
      # shell (Git Bash) would otherwise find its own MSYS perl first.
      - name: Perl for the vendored OpenSSL (Windows)
        if: runner.os == 'Windows'
        run: echo 'OPENSSL_SRC_PERL=C:\Strawberry\perl\bin\perl.exe' >> "$GITHUB_ENV"

      - name: Build
        run: cargo build --workspace --locked

      - name: Test
        env:
          # test.sh's environment: settings held in memory with a file of their
          # own, a pinned font size, temporary files in the job's own folder.
          # Both prefixes until the rename to RustSuite has landed.
          RUSTSUITE_SETTINGS: ${{ runner.temp }}/settings.json
          RUSTSUITE_SETTINGS: ${{ runner.temp }}/settings.json
          RUSTSUITE_TEST_IN_MEMORY_SETTINGS: "true"
          RUSTSUITE_TEST_IN_MEMORY_SETTINGS: "true"
          RUSTSUITE_FONT_SIZE: "11"
          RUSTSUITE_FONT_SIZE: "11"
          TMPDIR: ${{ runner.temp }}
          TMP: ${{ runner.temp }}
          TEMP: ${{ runner.temp }}
        run: |
          if [ "$RUNNER_OS" = Linux ]; then
            xvfb-run -a cargo test --workspace --locked
          else
            cargo test --workspace --locked
          fi

      - name: Clippy
        run: cargo clippy --workspace --all-targets --locked -- -D warnings

      # fxc.exe compiles the HLSL shaders only in release builds, and
      # +crt-static (.cargo/config.toml) shapes only the shipped program.
      - name: Release build (Windows)
        if: runner.os == 'Windows'
        run: cargo build --release --locked -p rustsuite
```

**System packages per OS.**
- **macOS:** none beyond the image (Xcode Command Line Tools, perl).
- **Ubuntu:** the apt list above.
- **Windows:** the image's MSVC Build Tools, Windows SDK (for fxc.exe) and Strawberry Perl.

---

## 5. Work packages for the fix phase

**Names and paths.**
- Areas and files are named as they are now. The rename to RustSuite lands before this phase,
  so each package applies its paths after the rename (crates/rustsuite-core becomes
  crates/rustsuite-core, and so on).

**Ownership.**
- Each file has exactly one owner.
- "Touches" lists files a package reads or calls into without editing.
- Of the crate manifests, only os-helpers edits crates/rustsuite-core/Cargo.toml, and it owns
  Cargo.lock.

**Order.** os-helpers, ci-tests, window-chrome and keys-input start first. The others start once
their dependencies are in.

**`os-helpers`: shared OS helpers and dependencies**
- **Scope:** extend `crates/rustsuite-core/src/core/os.rs`, which today holds only `Os::MAC` and
  `Os::WINDOWS`, with:
  - `command()` (CREATE_NO_WINDOW, null stdin),
  - `replace_file()`, `remove_file()` and `remove_dir_all()`, with the Windows retry on errors 5
    and 32,
  - `private_dir()` and `private_file()` (0700/0600; the Windows ACL from 1.8),
  - `guard_file_name()` (moved from custom_theme.rs:515-531, plus trailing dots and spaces),
  - `same_name()` (case-insensitive on macOS and Windows),
  - `attach_parent_console()` and `set_app_user_model_id()`,
  - `set_dark_caption()` (DWM, through raw-window-handle),
  - unit tests for all of these.

  Manifest changes in rustsuite-core/Cargo.toml:
  - windows-sys 0.61 (cfg(windows)), with the features:
    - Win32_Foundation
    - Win32_Storage_FileSystem
    - Win32_System_Console
    - Win32_System_Threading
    - Win32_System_JobObjects
    - Win32_System_Diagnostics_ToolHelp
    - Win32_Networking_WinSock
    - Win32_NetworkManagement_IpHelper
    - Win32_Security_Cryptography
    - Win32_Graphics_Dwm
    - Win32_UI_Shell
  - socket2 0.6
  - raw-window-handle 0.6
  - tokio's `signal` feature
- **Owns:** `crates/rustsuite-core/src/core/os.rs`, `crates/rustsuite-core/src/core/mod.rs`,
  `crates/rustsuite-core/Cargo.toml`, `Cargo.lock`
- **Depends on:** none

**`ci-tests`: CI, repository config and test portability**
- **Scope:** B1, B5, M4, M16, M17 (all but the embedded_browser test), M21, M23, m23. Add the
  section 4 workflow and `.gitattributes`.
- **Owns:**
  - `.github/workflows/ci.yml`
  - `.gitattributes` (new)
  - `.cargo/config.toml`
  - `crates/tools/proxy/tests/web_sockets_panel_test.rs`
  - `crates/rustsuite/tests/project_flows_test.rs`
  - `crates/rustsuite/tests/project_startup_dialog_test.rs`
  - `crates/tools/intruder/tests/rule_dialog_test.rs`
  - `crates/tools/intruder/tests/generators_test.rs`
  - `crates/tools/repeater/tests/repeater_test.rs`
  - `crates/rustsuite-core/tests/history_context_menu_test.rs`
  - `crates/rustsuite-core/tests/export_test.rs`
  - `crates/rustsuite/tests/app_main_test.rs`
  - `crates/rustsuite-core/src/core/java_text.rs`
- **Touches:** `test.sh`
- **Depends on:** none

**`window-chrome`: title bars, decorations, window kinds, app identity**
- **Scope:** B2, M1, M2, M3 (code), M5, m2, m12, m13, m14, m15.
- **Owns:**
  - `crates/rustsuite-ui/src/windows.rs`
  - `crates/rustsuite-ui/src/client_frame.rs` (new)
  - `crates/rustsuite-ui/src/lib.rs`
  - `crates/rustsuite-ui/src/file_chooser.rs`
  - `crates/rustsuite-ui/src/settings_dialog.rs`
  - `crates/tools/intruder/src/results_window.rs`
  - `crates/rustsuite/src/frame/title_bar.rs`
  - `crates/rustsuite/src/frame/suite_frame.rs`
- **Touches:** `crates/rustsuite/src/frame/menus.rs`, `crates/rustsuite-core/src/core/os.rs`
- **Depends on:** os-helpers (for m13 only; B2 and M1 can start at once)

**`keys-input`: shortcuts, modifiers, F10, PRIMARY selection**
- **Scope:** m16, m32, m3.
- **Owns:**
  - `crates/rustsuite/src/frame/hotkeys.rs`
  - `crates/rustsuite/src/frame/menus.rs`
  - `crates/rustsuite/src/settings/hotkeys_page.rs`
  - `crates/rustsuite-core/src/ui/hotkeys.rs`
  - `crates/rustsuite-ui/src/message_editor/menu.rs`
  - `crates/rustsuite-ui/src/message_editor/mod.rs`
  - `crates/rustsuite-ui/src/row_tree.rs`
  - `crates/rustsuite-ui/src/ui.rs`
  - `crates/tools/proxy/src/history_context_menu.rs`
- **Depends on:** none

**`startup-scale`: start, quit, scale and fonts**
- **Scope:**
  - Make `windows_subsystem` release-only.
  - m11 (signals).
  - M11 (the data folder at 0700).
  - M6 and m37 (scale).
  - m1 (fonts).
  - m29 (AppUserModelID).
  - The migration's renames through the retry (part of M7).
- **Owns:**
  - `crates/rustsuite/src/main.rs`
  - `crates/rustsuite/src/app.rs`
  - `crates/rustsuite-core/src/ui/main.rs`
  - `crates/rustsuite-core/src/ui/ui_scale.rs`
  - `crates/rustsuite-core/src/ui/theme.rs`
  - `crates/rustsuite-ui/src/theme.rs`
  - `crates/rustsuite/src/settings/interface_pages.rs`
  - `crates/rustsuite-core/src/core/migration.rs`
- **Touches:** `crates/rustsuite-core/src/core/os.rs`
- **Depends on:** os-helpers

**`files-projects`: saves, renames, projects and file names**
- **Scope:**
  - B4.
  - M7 (the settings, state_io and theme sites).
  - M8, M12, M13 (the core side), M14.
  - m20, m21, m22 (the settings pages).
- **Owns:**
  - `crates/rustsuite-core/src/ui/state_io.rs`
  - `crates/rustsuite-core/src/core/project_store.rs`
  - `crates/rustsuite/src/project/suite_frame.rs`
  - `crates/rustsuite/src/project/project_startup_dialog.rs`
  - `crates/rustsuite-core/src/core/settings.rs`
  - `crates/rustsuite-core/src/ui/custom_theme.rs`
  - `crates/rustsuite-core/src/ui/help_actions.rs`
  - `crates/rustsuite-core/src/ui/recent_projects.rs`
  - `crates/rustsuite-core/src/ui/file_chooser.rs`
  - `crates/rustsuite-core/src/ui/library_dialog.rs`
  - `crates/rustsuite/src/settings/tool_pages.rs`
- **Touches:** `crates/rustsuite-core/src/core/os.rs`
- **Depends on:** os-helpers

**`processes`: child processes, temporary files, CA file**
- **Scope:** B3, m4, m18, and the CA save through the retry (part of M7).
- **Owns:** `crates/rustsuite-core/src/core/launch.rs`,
  `crates/rustsuite-core/src/proxy/certificate_authority.rs`
- **Touches:** `crates/rustsuite-core/src/core/os.rs`
- **Depends on:** os-helpers

**`network-tls`: listeners, addresses and root stores**
- **Scope:** M18, M20, m24, m33, m34 (the PEM endpoint), and the socket test from "To confirm on
  the runners".
- **Owns:**
  - `crates/rustsuite-core/src/proxy/proxy_server.rs`
  - `crates/rustsuite-core/src/proxy/proxy_listener.rs`
  - `crates/rustsuite-core/src/proxy/local_addresses.rs`
  - `crates/rustsuite-core/src/core/network_config.rs`
  - `crates/rustsuite-core/tests/socket_platform_test.rs` (new)
- **Touches:** `crates/rustsuite-core/src/core/http_client.rs`, `crates/rustsuite-core/src/core/os.rs`
- **Depends on:** os-helpers

**`browser`: the testing browser and its tooling**
- **Scope:**
  - M19.
  - M17 (the embedded_browser test).
  - m5, m6, m7, m8, m22 (browser_flags.rs), m25, m26, m27, m28.
  - m35 (downloads).
  - The browser installer through the retry (part of M7).
- **Owns:**
  - `crates/rustsuite-core/src/proxy/embedded_browser.rs`
  - `crates/rustsuite-core/src/proxy/browser_flags.rs`
  - `crates/rustsuite-core/src/proxy/browser_installer.rs`
  - `crates/rustsuite-core/src/proxy/new_tab_page.rs`
  - `crates/rustsuite-core/src/proxy/browser_window_icon.rs`
  - `crates/rustsuite-core/src/proxy/browser_desktop_entry.rs`
  - `crates/tools/proxy/src/browser_settings_panel.rs`
- **Touches:** `crates/rustsuite-core/src/core/network_config.rs`,
  `crates/rustsuite-core/src/core/launch.rs`, `crates/rustsuite-core/src/core/os.rs`
- **Depends on:** os-helpers, network-tls

**`help-texts`: per-OS guidance and messages**
- **Scope:**
  - m34 (the texts of 1.11).
  - m36.
  - M13 (the UI side: listing leftovers).
  - The "~" texts.
- **Owns:** `crates/rustsuite/src/frame/help.rs`, `crates/rustsuite-core/src/proxy/start_page.rs`,
  `crates/tools/proxy/src/listener_dialog.rs`
- **Touches:** `crates/rustsuite-core/src/proxy/proxy_server.rs`,
  `crates/rustsuite-core/src/ui/help_actions.rs`
- **Depends on:** network-tls, files-projects

**`packaging`: packages, scripts, desktop entry, Windows resources**
- **Scope:**
  - M3 (the desktop files).
  - m9, m10, m17, m29 (VERSIONINFO), m30.
  - The 1.14 layout.
  - Update packaging.md: the windows_subsystem open issue at 138-139 is done; add the build lists.
- **Owns:**
  - `release.sh`, `build.sh`, `run.sh`
  - `package-appimage.sh`, `package-macos.sh`, `package-windows.sh`
  - `install-desktop.sh`, `publish.sh`
  - `icon/rustsuite.desktop`
  - `tools/versions`
  - `crates/rustsuite/build.rs`
  - `docs/porting/packaging.md`
  - `.github/workflows/linux-app.yml`, `.github/workflows/macos-app.yml`,
    `.github/workflows/windows-app.yml`
- **Touches:** `Cargo.lock`, `crates/rustsuite-ui/src/windows.rs` (the APP_ID value, "rustsuite")
- **Depends on:** os-helpers (this orders the Cargo.lock changes)
