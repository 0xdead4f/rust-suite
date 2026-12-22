//! The testing browser's own taskbar identity on Linux, so it is never mistaken for the user's everyday browser.

use super::browser_flags::user_home;
use super::embedded_browser::under;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

pub struct BrowserDesktopEntry;

const SIZES: [u32; 8] = [16, 22, 24, 32, 48, 64, 128, 256];

const ENTRY: &str = "[Desktop Entry]
Type=Application
Version=1.0
Name=RustSuite browser
Comment=The browser RustSuite opens, routed through its proxy
Exec=true
Icon=rustsuite-browser
Terminal=false
NoDisplay=true
StartupWMClass=rustsuite-browser
Categories=Network;Security;
";

/// `$XDG_DATA_HOME` where set to an absolute path, else `~/.local/share`.
fn data_home(xdg: Option<std::ffi::OsString>, home: &Path) -> PathBuf {
    xdg.map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| under(home, ".local/share"))
}

fn refresh_caches(data: &Path) {
    run(&["update-desktop-database", &data.join("applications").to_string_lossy()]);
    run(&["gtk-update-icon-cache", "-q", "-t", "-f", &under(data, "icons/hicolor").to_string_lossy()]);
    run(&["xdg-icon-resource", "forceupdate"]);
    // KDE sees a new entry only after its cache is rebuilt.
    run(&["kbuildsycoca6", "--noincremental"]);
    run(&["kbuildsycoca5", "--noincremental"]);
}

/// A tool that is not installed is skipped.
fn run(cmd: &[&str]) {
    let started = Command::new(cmd[0]).args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(mut child) = started {
        // Reaped off the caller's thread.
        let _ = std::thread::Builder::new().name("desktop-entry-tool".into()).spawn(move || child.wait());
    }
}

fn oval(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Path> {
    PathBuilder::from_oval(Rect::from_xywh(x, y, w, h)?)
}

impl BrowserDesktopEntry {
    pub const WM_CLASS: &'static str = "rustsuite-browser";

    /// Quiet on any failure: the browser still opens, only under a generic icon.
    pub fn install() {
        let _ = (|| -> io::Result<()> {
            let data = data_home(std::env::var_os("XDG_DATA_HOME"), &user_home());
            let apps = data.join("applications");
            let entry = apps.join(format!("{}.desktop", Self::WM_CLASS));
            let mut changed = false;
            if !entry.exists() || fs::read_to_string(&entry)? != ENTRY {
                fs::create_dir_all(&apps)?;
                fs::write(&entry, ENTRY)?;
                changed = true;
            }
            for s in SIZES {
                let dir = under(&data, &format!("icons/hicolor/{s}x{s}/apps"));
                let png = dir.join(format!("{}.png", Self::WM_CLASS));
                if png.exists() {
                    continue;
                }
                fs::create_dir_all(&dir)?;
                fs::write(&png, Self::icon(s).encode_png().map_err(io::Error::other)?)?;
                changed = true;
            }
            if changed {
                refresh_caches(&data);
            }
            Ok(())
        })();
    }

    pub fn icon(size: u32) -> Pixmap {
        let mut img = Pixmap::new(size, size).expect("an icon is at least a pixel wide");
        let u = size as f32 / 32.0; // design unit: the icon is laid out on a 32 grid
        let mut paint = Paint { anti_alias: true, ..Paint::default() };
        paint.set_color_rgba8(0xCE, 0x42, 0x2B, 0xFF);
        if let Some(disc) = oval(u, u, 30.0 * u, 30.0 * u) {
            img.fill_path(&disc, &paint, FillRule::Winding, Transform::identity(), None);
        }
        paint.set_color_rgba8(0xFF, 0xFF, 0xFF, 0xFF);
        let stroke = Stroke { width: (2.2 * u).max(1.0), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        let line = |x1: f32, y1: f32, x2: f32, y2: f32| {
            let mut pb = PathBuilder::new();
            pb.move_to((x1 * u).round(), (y1 * u).round());
            pb.line_to((x2 * u).round(), (y2 * u).round());
            pb.finish()
        };
        let shapes = [
            oval(7.0 * u, 7.0 * u, 18.0 * u, 18.0 * u), // globe
            oval(12.5 * u, 7.0 * u, 7.0 * u, 18.0 * u), // meridian
            line(7.0, 16.0, 25.0, 16.0),                // equator
            line(8.5, 11.5, 23.5, 11.5),
            line(8.5, 20.5, 23.5, 20.5),
        ];
        for shape in shapes.into_iter().flatten() {
            img.stroke_path(&shape, &paint, &stroke, Transform::identity(), None);
        }
        img
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_is_a_white_globe_on_a_rust_red_disc() {
        let img = BrowserDesktopEntry::icon(64);
        let at = |x: u32, y: u32| img.pixel(x, y).unwrap().demultiply();
        let corner = at(0, 0);
        assert_eq!(corner.alpha(), 0, "outside the disc is clear");
        let rim = at(32, 5);
        assert_eq!((rim.red(), rim.green(), rim.blue(), rim.alpha()), (0xCE, 0x42, 0x2B, 0xFF), "the red disc");
        let equator = at(32, 32);
        assert_eq!((equator.red(), equator.green(), equator.blue()), (0xFF, 0xFF, 0xFF), "the white equator");
        let png = img.encode_png().unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn the_entry_goes_where_xdg_data_home_says() {
        let home = Path::new("/home/u");
        assert_eq!(data_home(Some("/data".into()), home), Path::new("/data"));
        assert_eq!(data_home(None, home), home.join(".local").join("share"));
        assert_eq!(data_home(Some("relative".into()), home), home.join(".local").join("share"), "a relative path is ignored");
    }
}
