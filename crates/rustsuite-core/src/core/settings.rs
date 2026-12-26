use super::{CopyOnWriteList, os};
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

pub type SettingsListener = Arc<dyn Fn(&str) + Send + Sync>;
type ListenerFn = dyn Fn(&str) + Send + Sync;

/// When on, values live in [`TEST_VALUES`] instead of the user's settings file. Turned on by
/// [`Settings::in_memory`] or `RUSTSUITE_TEST_IN_MEMORY_SETTINGS=true`.
static TEST_STORE: LazyLock<AtomicBool> = LazyLock::new(|| AtomicBool::new(std::env::var("RUSTSUITE_TEST_IN_MEMORY_SETTINGS").is_ok_and(|v| v.eq_ignore_ascii_case("true"))));
static TEST_VALUES: LazyLock<Mutex<IndexMap<String, String>>> = LazyLock::new(Mutex::default);
/// One store for the whole process; `ui::Prefs` uses it too.
static PREFS: LazyLock<Mutex<FilePrefs>> = LazyLock::new(|| Mutex::new(FilePrefs::default()));

/// What follows a block's prefix in the key of its switch.
const SWITCH: &str = "overrideProject";

/// String-keyed settings. Each instance keeps the values it has seen, in the order it first saw
/// them, and falls back to the process-wide store. The values of a block overridden for the project
/// are only ever here: the user's own stay in the store.
pub struct Settings {
    values: Mutex<IndexMap<String, String>>,
    /// Whether values go to the settings file rather than the test store.
    persist: bool,
    listeners: CopyOnWriteList<ListenerFn>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::new()
    }
}

impl Settings {
    /// The blocks with an "Override options for this project only" switch, by the prefix their
    /// settings share.
    pub const OVERRIDABLE: [&'static str; 4] = ["auth.", "upstream.", "socks.", "tls.client."];

    pub fn new() -> Settings {
        Settings { values: Mutex::default(), persist: !Self::using_test_store(), listeners: CopyOnWriteList::default() }
    }

    /// Process-wide: from here on every `Settings::new()` is in memory too, and all share one store.
    pub fn in_memory() -> Settings {
        TEST_STORE.store(true, Ordering::SeqCst);
        Settings::new()
    }

    pub fn using_test_store() -> bool {
        TEST_STORE.load(Ordering::SeqCst)
    }

    pub fn get(&self, key: &str, def: &str) -> String {
        let mut values = self.values.lock();
        if let Some(v) = values.get(key) {
            return v.clone();
        }
        if in_project(&values, key) {
            return def.to_string();
        }
        let stored = if self.persist { PREFS.lock().get(key) } else { TEST_VALUES.lock().get(key).cloned() };
        let Some(v) = stored else { return def.to_string() };
        values.insert(key.to_string(), v.clone());
        v
    }

    pub fn set(&self, key: &str, value: &str) {
        if let Some(block) = switched_by(key) {
            let on = value == "true";
            if on != overridden(&self.values.lock(), block) {
                // The project starts from the user's values.
                let start = on.then(|| self.keys().into_iter().filter(|k| k.starts_with(block)).map(|k| (k.clone(), self.get(&k, ""))).collect());
                self.override_block(block, start);
            }
            return;
        }
        self.set_all(&[(key.to_string(), value)]);
    }

    /// Several at once, none of them a [switch](Self::is_switch): the settings file is written once for all.
    pub fn set_all(&self, changes: &[(String, &str)]) {
        {
            let mut values = self.values.lock();
            values.extend(changes.iter().map(|(key, value)| (key.clone(), value.to_string())));
            self.store(&values, &changes.iter().map(|(key, value)| (key.as_str(), Some(*value))).collect::<Vec<_>>());
        }
        changes.iter().for_each(|(key, _)| self.notify(key));
    }

    pub fn remove(&self, key: &str) {
        if switched_by(key).is_some() {
            return self.set(key, "false");
        }
        {
            let mut values = self.values.lock();
            values.shift_remove(key);
            self.store(&values, &[(key, None)]);
        }
        self.notify(key);
    }

    /// Nothing is stored of what the project overrides.
    fn store(&self, values: &IndexMap<String, String>, changes: &[(&str, Option<&str>)]) {
        let changes: Vec<_> = changes.iter().copied().filter(|(key, _)| !in_project(values, key)).collect();
        if changes.is_empty() {
            return;
        }
        if self.persist {
            PREFS.lock().put(&changes);
            return;
        }
        let mut stored = TEST_VALUES.lock();
        for (key, value) in changes {
            match value {
                Some(v) => stored.insert(key.to_string(), v.to_string()),
                None => stored.shift_remove(key),
            };
        }
    }

    /// Whether `key` is the switch of a block that can be overridden for a project.
    pub fn is_switch(key: &str) -> bool {
        switched_by(key).is_some()
    }

    /// Give a block the project's values, or with `None` the user's own again.
    fn override_block(&self, block: &str, project: Option<Vec<(String, String)>>) {
        let mut changed: Vec<String> = self.keys().into_iter().filter(|k| k.starts_with(block)).collect();
        let switch = format!("{block}{SWITCH}");
        {
            let mut values = self.values.lock();
            values.retain(|k, _| !k.starts_with(block));
            values.insert(switch.clone(), project.is_some().to_string());
            for (k, v) in project.into_iter().flatten().filter(|(k, _)| *k != switch) {
                changed.push(k.clone());
                values.insert(k, v);
            }
        }
        changed.push(switch);
        for k in changed {
            self.notify(&k);
        }
    }

    pub fn keys(&self) -> Vec<String> {
        let values = self.values.lock();
        let mut out: Vec<String> = values.keys().cloned().collect();
        let stored: Vec<String> = if self.persist { PREFS.lock().map().keys().cloned().collect() } else { TEST_VALUES.lock().keys().cloned().collect() };
        for k in stored {
            if !out.contains(&k) {
                out.push(k);
            }
        }
        out
    }

    /// True only for "true", in any case.
    pub fn get_bool(&self, k: &str, def: bool) -> bool {
        self.get(k, if def { "true" } else { "false" }).eq_ignore_ascii_case("true")
    }

    pub fn set_bool(&self, k: &str, v: bool) {
        self.set(k, if v { "true" } else { "false" });
    }

    pub fn get_int(&self, k: &str, def: i32) -> i32 {
        self.get(k, &def.to_string()).parse().unwrap_or(def)
    }

    pub fn set_int(&self, k: &str, v: i32) {
        self.set(k, &v.to_string());
    }

    pub fn snapshot(&self) -> Vec<(String, String)> {
        self.values.lock().iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    /// Take over the settings of a project: what the project before it overrode goes, and a block
    /// this one overrides holds only what it brings.
    pub fn restore(&self, m: &[(String, String)]) {
        for block in Self::OVERRIDABLE {
            let theirs = m.iter().filter(|(k, _)| k.starts_with(block)).cloned().collect::<IndexMap<_, _>>();
            let on = overridden(&theirs, block);
            if on || overridden(&self.values.lock(), block) {
                self.override_block(block, on.then(|| theirs.into_iter().collect()));
            }
        }
        for (k, v) in m {
            self.set(k, v);
        }
    }

    pub fn add_listener(&self, l: SettingsListener) {
        self.listeners.add(l);
    }

    pub fn remove_listener(&self, l: &SettingsListener) {
        self.listeners.remove(l);
    }

    /// [`add_listener`](Self::add_listener) until the guard returned is dropped.
    pub fn watch(self: &Arc<Self>, l: impl Fn(&str) + Send + Sync + 'static) -> SettingsWatch {
        let listener: SettingsListener = Arc::new(l);
        self.add_listener(listener.clone());
        SettingsWatch { settings: self.clone(), listener }
    }

    fn notify(&self, key: &str) {
        for l in self.listeners.snapshot().iter() {
            l(key);
        }
    }
}

/// A listener that is removed when this goes ([`Settings::watch`]).
#[must_use]
pub struct SettingsWatch {
    settings: Arc<Settings>,
    listener: SettingsListener,
}

impl Drop for SettingsWatch {
    fn drop(&mut self) {
        self.settings.remove_listener(&self.listener);
    }
}

/// The block `key` is the switch of.
fn switched_by(key: &str) -> Option<&str> {
    key.strip_suffix(SWITCH).filter(|block| Settings::OVERRIDABLE.contains(block))
}

fn overridden(values: &IndexMap<String, String>, block: &str) -> bool {
    values.get(&format!("{block}{SWITCH}")).is_some_and(|v| v == "true")
}

/// Whether `key` is the project's: its block is overridden, or it is the switch itself.
fn in_project(values: &IndexMap<String, String>, key: &str) -> bool {
    switched_by(key).is_some() || Settings::OVERRIDABLE.iter().any(|block| key.starts_with(block) && overridden(values, block))
}

/// `~/.rustsuite/settings.json`, or where `RUSTSUITE_SETTINGS` says.
pub(crate) fn settings_file() -> Option<PathBuf> {
    let moved = std::env::var_os("RUSTSUITE_SETTINGS").filter(|p| !p.is_empty());
    moved.map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".rustsuite").join("settings.json")))
}

pub(crate) fn file_pref(key: &str) -> Option<String> {
    PREFS.lock().get(key)
}

pub(crate) fn set_file_pref(key: &str, value: Option<&str>) {
    PREFS.lock().put(&[(key, value)]);
}

/// The settings file: read once, read again before each change so that another process's changes
/// are kept, and written whole through a temporary file, so a reader never sees it half written.
#[derive(Default)]
struct FilePrefs {
    map: Option<Map<String, Value>>,
    /// Changes the file did not take; written again with the next one.
    unsaved: IndexMap<String, Option<String>>,
}

impl FilePrefs {
    fn read() -> Option<Map<String, Value>> {
        serde_json::from_slice(&std::fs::read(settings_file()?).ok()?).ok()
    }

    fn map(&mut self) -> &mut Map<String, Value> {
        self.map.get_or_insert_with(|| Self::read().unwrap_or_default())
    }

    fn get(&mut self, key: &str) -> Option<String> {
        self.map().get(key).map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
    }

    /// A failure is logged; the change stays in memory.
    fn put(&mut self, changes: &[(&str, Option<&str>)]) {
        if let Some(now) = Self::read() {
            self.map = Some(now);
        }
        self.unsaved.extend(changes.iter().map(|(key, value)| (key.to_string(), value.map(str::to_string))));
        let map = self.map.get_or_insert_default();
        for (k, v) in &self.unsaved {
            match v {
                Some(v) => map.insert(k.clone(), v.as_str().into()),
                None => map.remove(k),
            };
        }
        let Some(path) = settings_file() else { return };
        let Ok(text) = serde_json::to_string_pretty(map) else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        match std::fs::write(&tmp, text).and_then(|()| os::replace_file(&tmp, &path)) {
            Ok(()) => self.unsaved.clear(),
            Err(e) => {
                let _ = os::remove_file(&tmp);
                let keys = changes.iter().map(|(key, _)| *key).collect::<Vec<_>>().join(", ");
                super::Debug::error(&format!("could not save the setting {keys} to {}", path.display()), Some(&e));
            }
        }
    }
}
