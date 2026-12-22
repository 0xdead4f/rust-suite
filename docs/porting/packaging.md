# Port notes: packaging and release

Java files: release.sh, package-macos.sh, package-appimage.sh, package-windows.sh, publish.sh,
install-desktop.sh, tools/smoke-test-linux.sh, tools/smoke-test-macos.sh,
tools/smoke-test-windows.ps1, .github/workflows/*.yml, icon/, MAINTAINING.md (release process).

The scripts keep their names, options and outputs. None of them runs java, javac, jar, jlink,
jpackage or keytool: the app is `cargo build --release`, and the bundles are put together by the
scripts themselves. No package carries Java.

## Building a release

```
./release.sh            # dist/rustsuite_<timestamp>/
./package-appimage.sh   # Linux (uname -m)  -> dist/rustsuite-<arch>.appimage (x86_64 is pinned)
./package-macos.sh      # Apple Silicon Mac -> dist/rustsuite-macos-arm64.dmg (and build/mac/RustSuite.app)
./package-windows.sh    # Git Bash, Win x64 -> dist/rustsuite-windows-x64.zip (and build/windows/RustSuite)
tools/smoke-test-linux.sh | tools/smoke-test-macos.sh | tools/smoke-test-windows.ps1
./publish.sh <notes.md>  then  ./publish.sh --publish <timestamp>
./install-desktop.sh [--system]                      # Linux only: this checkout's menu entry
```

`release.sh` stands where Java's release jar stood. It names the build with a UTC timestamp
(`RUSTSUITE_BUILD` overrides it, as in Java), compiles with
`RUSTSUITE_VERSION=<timestamp> cargo build --release --locked -p rustsuite` (so
`rustsuite_core::core::VERSION` and the title carry it), and writes `dist/rustsuite_<timestamp>/`
holding exactly `rustsuite` (`rustsuite.exe`), the program. The three newest are kept. Only
release builds are shipped: a Windows debug build reads its shaders from the build machine's
cargo registry at run time, so it does not start anywhere else.

The package scripts run `release.sh` and place the parts where the app looks for them (nothing is
written inside a package):

| Part | Release folder | macOS (`RustSuite.app/Contents/`) | AppImage (`AppDir/`) | Windows (`RustSuite/`) |
|---|---|---|---|---|
| program | `rustsuite[.exe]` | `MacOS/RustSuite` | `usr/bin/RustSuite` (started by `AppRun`) | `RustSuite.exe` |
| icon | in the program | `Resources/RustSuite.icns` (from `icon/rustsuite.svg`) | `rustsuite.png` (256 px) + `rustsuite.desktop` | in the program (`crates/rustsuite/build.rs`) |
| version | in the program | `Info.plist` | in the program | VERSIONINFO in the program (`crates/rustsuite/build.rs`) |

No package carries the browser: the app downloads it on first use (`BrowserInstaller`, pinned
to the CHROMIUM_* values in tools/versions) into `~/.rustsuite/bundled/browser`, or into `browser/`
of a writable product folder (never inside a macOS app bundle). The Java runtime is gone from
every package.

- macOS: `Info.plist` is written by the script (identifier `dev.rustsuite.RustSuite`,
  name "RustSuite", version `2026.1203.190612` from `20261203-190612`, minimum macOS 12.0,
  `PkgInfo`). The app is signed, then `codesign --verify --deep --strict`, copied to
  `build/mac`, and put in the HFS+ ULFO disk image with an Applications link, as before.
  With `MACOS_SIGN_IDENTITY` (a Developer ID Application certificate in the keychain) and
  `MACOS_NOTARY_PROFILE` (saved by `xcrun notarytool store-credentials`), the app is signed with
  the hardened runtime, and the disk image is signed, notarized and stapled. Without them the app
  is signed ad hoc and not notarized.
- AppImage: one per architecture, named by `uname -m`. appimagetool and the type-2 runtime are
  fetched pinned to `tools/versions` and checked by sha256, as before; only x86_64 is pinned, so
  an arm64 AppImage needs the two `_aarch64` hashes (and arm64 Chromium pins for the browser).
  `AppRun` only sets `MALLOC_ARENA_MAX=2` and starts the program. The desktop entry is
  `rustsuite.desktop` with `StartupWMClass=rustsuite`, the windows' app id (the Wayland app_id
  and the X11 WM_CLASS), so docks match the windows to it, and `Exec=RustSuite %f`.
- Windows: the zip is written by `zip`, or by Windows' own `tar.exe` where Git Bash has no zip
  (it replaces `jar cfM`). `RustSuite.exe` is a GUI-subsystem program with the icon, a
  VERSIONINFO resource (its numbers the crate version, its texts the build's name), the
  PerMonitorV2 manifest GPUI embeds, and the C runtime linked statically (`.cargo/config.toml`).
  With `WINDOWS_SIGN_PFX` (a .pfx file) and `WINDOWS_SIGN_PASSWORD` it is Authenticode-signed
  with the Windows SDK's signtool and an RFC 3161 time stamp; otherwise it is not signed.
- Signing in the workflows: `macos-app.yml` uses the secrets `MACOS_CERTIFICATE` (the .p12 in
  base64), `MACOS_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_TEAM_ID` and `APPLE_APP_PASSWORD` (an
  app-specific password); `windows-app.yml` uses `WINDOWS_CERTIFICATE` (the .pfx in base64) and
  `WINDOWS_CERTIFICATE_PASSWORD`. Without them the builds are signed as above.

## Workflows

- `ci.yml`: `cargo build`, `cargo test` and `cargo clippy` with warnings as errors over the
  workspace, `--locked`, on macOS arm64, Linux x86_64 (tests under `xvfb-run`) and Windows x86_64,
  fetching nothing (the tests do not need the browser). The toolchain is
  `rustup toolchain install` of `rust-toolchain.toml`.
- `linux-app.yml`, `macos-app.yml`, `windows-app.yml`: run by hand with an optional release tag,
  as before: toolchain, the package script, the smoke test, the artifact, and the upload to the
  named release with its sha256.
  Linux builds on ubuntu-22.04 and installs a software Vulkan driver (mesa) for the test.

`publish.sh` is unchanged: it drafts the release, starts the three workflows and, with
`--publish`, checks every asset is attached, makes the draft latest and verifies the permanent
links.

## Building and testing day to day

The same cargo commands on every OS (in Git Bash, PowerShell or a unix shell):

```
cargo build -p rustsuite                                # target/debug/rustsuite[.exe]
cargo run -p rustsuite                                  # build and start it
cargo build --release -p rustsuite                      # what ./build.sh does
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
./test.sh                                               # the tests (Git Bash on Windows)
```

`test.sh` runs `cargo test --workspace` with a settings file of the run's own, settings held in
memory, the font size pinned and a private temporary folder. The same in PowerShell, in a new
window (the variables stay set until it is closed):

```powershell
$t = Join-Path ([IO.Path]::GetTempPath()) "rustsuite-test-$PID"
New-Item -ItemType Directory -Force "$t\tmp" | Out-Null
$env:RUSTSUITE_SETTINGS = "$t\settings.json"
$env:RUSTSUITE_TEST_IN_MEMORY_SETTINGS = 'true'
$env:RUSTSUITE_FONT_SIZE = '11'
$env:TMP = "$t\tmp"
$env:TEMP = "$t\tmp"
cargo test --workspace
```

## Build requirements

**macOS:** the Xcode Command Line Tools (clang, the SDK) and the system perl, for the vendored
OpenSSL. No Metal toolchain: the shaders compile at run time.

**Linux build:**

| Distribution | Packages |
|---|---|
| Debian/Ubuntu | `build-essential pkg-config perl libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libx11-xcb-dev libwayland-dev libfontconfig-dev libfreetype-dev zlib1g-dev` |
| Fedora | `gcc pkgconf-pkg-config perl perl-FindBin perl-IPC-Cmd perl-File-Compare perl-File-Copy libxkbcommon-devel libxkbcommon-x11-devel libxcb-devel libX11-devel wayland-devel fontconfig-devel freetype-devel zlib-devel` |
| Arch | `base-devel pkgconf perl libxkbcommon libxkbcommon-x11 libxcb libx11 wayland fontconfig freetype2 zlib` |

**Linux runtime:** libxkbcommon0, libxkbcommon-x11-0, libxcb1, libwayland-client0,
libfontconfig1, libfreetype6 and zlib1g; a Vulkan driver (libvulkan1 and mesa-vulkan-drivers) or
EGL/GLES (libegl1, Mesa) for the GL fallback; an X11 or Wayland session.

**Windows:**
- Visual Studio 2022 Build Tools with "Desktop development with C++" (MSVC v143 and a Windows
  10/11 SDK).
- Release builds compile GPUI's HLSL shaders with the SDK's `fxc.exe`, found on PATH or in the
  SDK; set `GPUI_FXC_PATH` to the file if it is elsewhere. Debug builds need no fxc.exe but run
  only on the machine that built them (see above).
- A Windows perl (Strawberry Perl) for the vendored OpenSSL. Git Bash puts its own MSYS perl
  first, which cannot configure OpenSSL: point `OPENSSL_SRC_PERL` at the Windows one before
  running the scripts, as `windows-app.yml` does.
- Git for Windows, for the bash scripts.
- The C runtime is linked statically (`+crt-static` in `.cargo/config.toml`), so users need no
  Visual C++ runtime.

## Smoke tests

A subset of the Java checks, against the new layouts: the app starts with a new project on the
command line (which skips the startup dialog), the test waits up to 180 s for the proxy listener
on 127.0.0.1:8080 to accept a connection, then checks HTTP through the proxy to a small local
target (Python's `http.server`; the runner's `python` on Windows, instead of a Java one) and
HTTPS to example.com trusting the proxy's CA (fetched from `http://rustsuite/cert/der`). macOS
also verifies the app's signature.

## Deviations from the Java

- No Java runtime ships: the app is native, so no jpackage launcher and no JVM options.
- `AppRun` drops the Java-only parts: the HiDPI probe (`--print-scale`, `sun.java2d.uiScale`;
  the app applies `RUSTSUITE_SCALE` and its saved scale itself), `_JAVA_AWT_WM_NONREPARENTING`,
  and the `~/.rustsuite/memory-mb` heap limit (`-Xmx`): a native program has no heap ceiling to
  set.
- `install-desktop.sh` runs on Linux only, points the menu entry at `target/release/rustsuite`
  (Java: `run.sh`) and installs the PNG sizes from `crates/rustsuite-ui/assets/icons` (Java
  rendered them with `opensuite.ui.AppIcon` from the jar).
- The release is a folder, `dist/rustsuite_<timestamp>/`, not a jar; the Windows package has no
  `app/` subfolder.
- The Windows program's version resource takes its numbers from the crate version, since a
  timestamp does not fit its 16-bit fields (jpackage's `--app-version`); it has no vendor.
- The AppImage's C library floor is the build machine's (ubuntu-22.04, glibc 2.35), not
  Temurin's 2.17: a native program links against the C library it is built on. ponytail: built on
  the oldest GitHub runner; a manylinux-style container build lowers the floor if it matters.

## Open issues

- Not run here: the AppImage and Windows scripts, the smoke tests and the workflows need their
  platforms and a working app.
