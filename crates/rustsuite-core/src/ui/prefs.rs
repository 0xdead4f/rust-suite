//! The preferences read at start-up, before any `core::Settings` is bound. They go through the same
//! process-wide store, so neither writer loses the other's keys.

pub struct Prefs;

impl Prefs {
    pub fn get(key: &str) -> Option<String> {
        crate::core::settings::file_pref(key)
    }

    /// `None` removes it. Failures are ignored.
    pub fn put(key: &str, value: Option<&str>) {
        crate::core::settings::set_file_pref(key, value);
    }
}
