//! The interface scale. On X11 GPUI scales whole windows by it; elsewhere GPUI takes its scale from
//! the display only, so the chosen one enlarges the interface font (`Theme::base_font_size`). A
//! change restarts the application.

use super::Prefs;
use crate::core::{Debug, os};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

static SCALES_WINDOWS: AtomicBool = AtomicBool::new(false);

pub struct UiScale;

impl UiScale {
    const VARIABLE: &str = "RUSTSUITE_SCALE";
    const X11_VARIABLE: &str = "GPUI_X11_SCALE_FACTOR";
    pub const PREF_KEY: &'static str = "ui.scale";
    pub const MIN: f64 = 0.75;
    pub const MAX: f64 = 3.0;

    /// The launch flag, else the one chosen in the settings, else 1.0.
    pub fn desired() -> f64 {
        if let Ok(flag) = std::env::var(Self::VARIABLE)
            && let Ok(v) = flag.trim().parse::<f64>()
        {
            return Self::clamp(v);
        }
        Prefs::get(Self::PREF_KEY).and_then(|s| s.trim().parse::<f64>().ok()).map_or(1.0, Self::clamp)
    }

    /// 1.0 asked for is still a choice.
    pub fn chosen() -> bool {
        std::env::var_os(Self::VARIABLE).is_some() || Self::has_saved()
    }

    pub fn clamp(v: f64) -> f64 {
        v.clamp(Self::MIN, Self::MAX)
    }

    pub fn has_saved() -> bool {
        Prefs::get(Self::PREF_KEY).is_some()
    }

    /// The next start follows the system's setting again.
    pub fn clear_saved() {
        Prefs::put(Self::PREF_KEY, None);
    }

    fn save(v: f64) {
        Prefs::put(Self::PREF_KEY, Some(&format!("{v:?}")));
    }

    /// On X11, hands a chosen scale to GPUI, which then scales whole windows. Call before any
    /// other thread starts.
    pub fn apply_to_windows() {
        if Self::reaches_windows(|k| std::env::var_os(k), Self::chosen) {
            // SAFETY: called first thing in `main`, before any other thread reads the environment.
            unsafe { std::env::set_var(Self::X11_VARIABLE, format!("{:?}", Self::desired())) };
            SCALES_WINDOWS.store(true, Ordering::Relaxed);
        }
    }

    /// Whether the scale is the windows' (X11) rather than the font's.
    pub fn scales_windows() -> bool {
        SCALES_WINDOWS.load(Ordering::Relaxed)
    }

    /// An X11 session (as GPUI picks it: Wayland when `WAYLAND_DISPLAY` is set), a scale chosen,
    /// and none given to GPUI already.
    fn reaches_windows(var: impl Fn(&str) -> Option<OsString>, chosen: impl FnOnce() -> bool) -> bool {
        let set = |k: &str| var(k).is_some_and(|v| !v.is_empty());
        cfg!(target_os = "linux") && set("DISPLAY") && !set("WAYLAND_DISPLAY") && !set(Self::X11_VARIABLE) && chosen()
    }

    /// `program` with `args`, less what the launcher set for this process: the scale it was
    /// given would win over the saved one, and the rest names an AppImage mount about to go.
    fn again(program: &Path, args: &[String]) -> Command {
        let mut cmd = os::command(program);
        cmd.args(args);
        for k in [Self::VARIABLE, "APPDIR", "ARGV0", "OWD"].into_iter().chain(Self::scales_windows().then_some(Self::X11_VARIABLE)) {
            cmd.env_remove(k);
        }
        cmd
    }

    /// Save a new scale and start this application again with `args`. Returns whether it started: the
    /// caller then closes the session and exits.
    #[must_use]
    pub fn change_to(scale: f64, args: &[String]) -> bool {
        Self::save(Self::clamp(scale));
        // An AppImage is started itself: the program's own mount goes away with this process.
        let image = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|f| cfg!(target_os = "linux") && f.is_file());
        let started = image.map_or_else(std::env::current_exe, Ok).and_then(|p| Self::again(&p, args).spawn());
        if let Err(e) = &started {
            Debug::error("could not start the application again", Some(e));
        }
        started.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restarted_copy_is_not_given_the_launchers_scale() {
        let cmd = UiScale::again(Path::new("app"), &["/p.rsuite".to_string()]);
        assert!(cmd.get_envs().any(|(k, v)| k == UiScale::VARIABLE && v.is_none()));
        assert!(!cmd.get_envs().any(|(k, _)| k == UiScale::X11_VARIABLE), "one the user set is kept");
        assert!(cmd.get_args().eq(["/p.rsuite"]));
        SCALES_WINDOWS.store(true, Ordering::Relaxed);
        let cmd = UiScale::again(Path::new("app"), &[]);
        SCALES_WINDOWS.store(false, Ordering::Relaxed);
        assert!(cmd.get_envs().any(|(k, v)| k == UiScale::X11_VARIABLE && v.is_none()), "the new scale is the copy's to give");
    }

    #[test]
    fn a_chosen_scale_reaches_the_windows_on_x11_only() {
        let env = |vars: &'static [(&'static str, &'static str)]| move |k: &str| vars.iter().find(|(n, _)| *n == k).map(|(_, v)| OsString::from(v));
        let x11 = cfg!(target_os = "linux");
        assert_eq!(UiScale::reaches_windows(env(&[("DISPLAY", ":0")]), || true), x11);
        assert_eq!(UiScale::reaches_windows(env(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "")]), || true), x11, "an empty one is unset");
        assert!(!UiScale::reaches_windows(env(&[("DISPLAY", ":0")]), || false), "nothing chosen");
        assert!(!UiScale::reaches_windows(env(&[("DISPLAY", ":0"), ("WAYLAND_DISPLAY", "wayland-0")]), || true), "Wayland");
        assert!(!UiScale::reaches_windows(env(&[("DISPLAY", ":0"), ("GPUI_X11_SCALE_FACTOR", "2")]), || true), "the user's own");
        assert!(!UiScale::reaches_windows(env(&[]), || true), "no display");
    }
}
