//! Puts RustSuite's icon on the testing browser's X11 windows by rewriting their `_NET_WM_ICON`.

use super::browser_desktop_entry::BrowserDesktopEntry;
use super::browser_flags::user_home;
use super::embedded_browser::{BrowserProcess, exit_code};
use crate::core::{Bytes, Debug, os};
use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Only windows of the class RustSuite launched the browser with are touched. A Python helper writes the property:
/// the icon array is larger than the command-line property tools accept.
pub struct BrowserWindowIcon;

const SIZES: [u32; 6] = [16, 24, 32, 48, 64, 128];

const HELPER: &str = r#"import ctypes, struct, sys
icon_file, wm_class = sys.argv[1], sys.argv[2].encode()
X = ctypes.CDLL("libX11.so.6")
vp, ul, ci = ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int
X.XOpenDisplay.restype = vp; X.XOpenDisplay.argtypes = [ctypes.c_char_p]
X.XDefaultRootWindow.restype = ul; X.XDefaultRootWindow.argtypes = [vp]
X.XInternAtom.restype = ul; X.XInternAtom.argtypes = [vp, ctypes.c_char_p, ci]
X.XQueryTree.argtypes = [vp, ul, ctypes.POINTER(ul), ctypes.POINTER(ul), ctypes.POINTER(ctypes.POINTER(ul)), ctypes.POINTER(ctypes.c_uint)]
X.XGetWindowProperty.argtypes = [vp, ul, ul, ctypes.c_long, ctypes.c_long, ci, ul, ctypes.POINTER(ul), ctypes.POINTER(ci), ctypes.POINTER(ul), ctypes.POINTER(ul), ctypes.POINTER(ctypes.c_void_p)]
X.XChangeProperty.argtypes = [vp, ul, ul, ul, ci, ci, vp, ci]
X.XFree.argtypes = [vp]; X.XFlush.argtypes = [vp]; X.XCloseDisplay.argtypes = [vp]
d = X.XOpenDisplay(None)
if not d: sys.exit(0)
A = lambda n: X.XInternAtom(d, n, 0)
WM_CLASS, STRING, ICON, CARDINAL, MARK = A(b"WM_CLASS"), A(b"STRING"), A(b"_NET_WM_ICON"), A(b"CARDINAL"), A(b"_RUSTSUITE_ICON")
def prop(w, atom, typ):
    t, f, n, b, p = ul(), ci(), ul(), ul(), ctypes.c_void_p()
    if X.XGetWindowProperty(d, w, atom, 0, 4096, 0, typ, ctypes.byref(t), ctypes.byref(f), ctypes.byref(n), ctypes.byref(b), ctypes.byref(p)) != 0 or not p.value:
        return None
    out = ctypes.string_at(p.value, n.value * (8 if f.value == 32 else f.value // 8))
    X.XFree(p); return out
def children(w):
    r, par, kids, n = ul(), ul(), ctypes.POINTER(ul)(), ctypes.c_uint()
    if not X.XQueryTree(d, w, ctypes.byref(r), ctypes.byref(par), ctypes.byref(kids), ctypes.byref(n)): return []
    out = [kids[i] for i in range(n.value)]
    if n.value: X.XFree(kids)
    return out
raw = open(icon_file, "rb").read()
vals = struct.unpack("<%dI" % (len(raw) // 4), raw)
arr = (ul * len(vals))(*vals)
one = (ul * 1)(1)
done = 0
root = X.XDefaultRootWindow(d)
level = children(root)
for depth in range(3):
    nxt = []
    for w in level:
        c = prop(w, WM_CLASS, STRING)
        if c and wm_class in c.split(b"\0"):
            if prop(w, MARK, CARDINAL) is None:
                X.XChangeProperty(d, w, ICON, CARDINAL, 32, 0, arr, len(vals))
                X.XChangeProperty(d, w, MARK, CARDINAL, 32, 0, one, 1)
                done += 1
        else:
            nxt.extend(children(w))
    level = nxt
X.XFlush(d); X.XCloseDisplay(d)
print(done)
"#;

/// "null" when the variable is unset.
fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| "null".into())
}

/// The helper's exit code and its trimmed output.
fn brand(helper: &Path, icon: &Path) -> io::Result<(i32, String)> {
    let (mut from, to) = io::pipe()?;
    let mut p = os::command("python3").arg("-I").arg(helper).arg(icon).arg(BrowserDesktopEntry::WM_CLASS).stdout(to.try_clone()?).stderr(to).spawn()?;
    let mut said = Vec::new();
    from.read_to_end(&mut said)?;
    let rc = exit_code(p.wait()?);
    Ok((rc, Bytes::trim(&String::from_utf8_lossy(&said)).to_string()))
}

impl BrowserWindowIcon {
    pub fn watch(browser: Arc<BrowserProcess>) {
        if std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let dir = user_home().join(".rustsuite").join("browser");
        let helper = dir.join("brand-window.py");
        let icon = dir.join("window-icon.argb");
        let written = (|| -> io::Result<()> {
            fs::create_dir_all(&dir)?;
            fs::write(&helper, HELPER)?;
            if !icon.exists() {
                fs::write(&icon, Self::icon_data())?;
            }
            Ok(())
        })();
        if written.is_err() {
            return;
        }
        let log = dir.join("window-icon.log");
        let _ = std::thread::Builder::new().name("browser-icon".into()).spawn(move || {
            let (mut idle, mut branded) = (0, false);
            let _ = fs::write(&log, format!("session={} desktop={} display={}\n", env("XDG_SESSION_TYPE"), env("XDG_CURRENT_DESKTOP"), env("DISPLAY")));
            while browser.is_alive() {
                match brand(&helper, &icon) {
                    Ok((rc, out)) => {
                        if (rc != 0 || out != "0")
                            && let Ok(mut f) = fs::OpenOptions::new().append(true).open(&log)
                        {
                            let _ = writeln!(f, "rc={rc} {out}");
                        }
                        if rc != 0 {
                            idle += 1;
                            if idle > 3 {
                                return; // no Python or no X library: give up quietly
                            }
                        } else if out == "0" && branded {
                            // All branded; a later window gets its icon from the desktop entry, through its class.
                            return;
                        }
                        branded |= rc == 0 && out != "0";
                        std::thread::sleep(Duration::from_millis(if out == "0" { 1500 } else { 500 }));
                    }
                    Err(e) => {
                        // One failed probe stops the icon mirror for this session.
                        Debug::error("browser window icon watcher failed; icon mirroring stopped", Some(&e));
                        return;
                    }
                }
            }
        });
    }

    /// Little-endian 32-bit words: per size, width, height, then ARGB pixels.
    fn icon_data() -> Vec<u8> {
        let mut b = Vec::new();
        for s in SIZES {
            b.extend(s.to_le_bytes());
            b.extend(s.to_le_bytes());
            for p in BrowserDesktopEntry::icon(s).pixels() {
                let c = p.demultiply();
                let argb = u32::from(c.alpha()) << 24 | u32::from(c.red()) << 16 | u32::from(c.green()) << 8 | u32::from(c.blue());
                b.extend(argb.to_le_bytes());
            }
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_property_is_each_size_then_its_argb_pixels() {
        let data = BrowserWindowIcon::icon_data();
        let words: usize = SIZES.iter().map(|&s| 2 + (s * s) as usize).sum();
        assert_eq!(data.len(), words * 4);
        assert_eq!(&data[..8], &[16, 0, 0, 0, 16, 0, 0, 0]);
        // Row 8, column 1 of the 16 px icon: inside the red disc, clear of the globe.
        let at = 8 + (8 * 16 + 1) * 4;
        assert_eq!(&data[at..at + 4], &[0x2B, 0x42, 0xCE, 0xFF]);
        assert!(HELPER.starts_with("import ctypes, struct, sys\n") && HELPER.contains(r#"c.split(b"\0")"#));
        assert!(HELPER.ends_with("print(done)\n"));
    }
}
