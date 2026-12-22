use super::{Debug, Scope, Settings, SettingsListener};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use parking_lot::Mutex;
use std::sync::{Arc, Weak};

/// A scope kept under one settings key, as JSON in base64, so it travels with the project. It
/// follows the setting when that changes.
pub struct StoredScope {
    settings: Arc<Settings>,
    key: String,
    /// Shared, so an editor edits the very scope the context uses.
    scope: Arc<Scope>,
    saved: Mutex<String>,
}

impl StoredScope {
    pub fn new(settings: &Arc<Settings>, key: &str) -> Arc<StoredScope> {
        let me = Arc::new(StoredScope { settings: Arc::clone(settings), key: key.to_string(), scope: Arc::new(Scope::new()), saved: Mutex::new(String::new()) });
        me.load();
        let weak: Weak<StoredScope> = Arc::downgrade(&me);
        let follow: SettingsListener = Arc::new(move |k: &str| {
            if let Some(me) = weak.upgrade()
                && me.key == k
            {
                me.load();
            }
        });
        settings.add_listener(follow);
        me
    }

    pub fn scope(&self) -> &Arc<Scope> {
        &self.scope
    }

    /// Call after editing the rules.
    pub fn save(&self) {
        let text = if self.scope.include().is_empty() && self.scope.exclude().is_empty() {
            String::new()
        } else {
            match serde_json::to_vec(&*self.scope) {
                Ok(bytes) => STANDARD.encode(bytes),
                Err(e) => {
                    Debug::error(&format!("could not save the scope stored under {}", self.key), Some(&e));
                    return;
                }
            }
        };
        {
            let mut saved = self.saved.lock();
            if text == *saved {
                return;
            }
            saved.clone_from(&text);
        }
        if text.is_empty() {
            self.settings.remove(&self.key);
        } else {
            self.settings.set(&self.key, &text);
        }
    }

    fn load(&self) {
        let text = self.settings.get(&self.key, "");
        {
            let mut saved = self.saved.lock();
            if text == *saved {
                return;
            }
            saved.clone_from(&text);
        }
        self.scope.include_mut().clear();
        self.scope.exclude_mut().clear();
        if text.is_empty() {
            return;
        }
        let read = STANDARD.decode(text.as_bytes()).map_err(anyhow::Error::from).and_then(|b| serde_json::from_slice::<Scope>(&b).map_err(anyhow::Error::from));
        match read {
            Ok(read) => {
                self.scope.include_mut().extend(read.include());
                self.scope.exclude_mut().extend(read.exclude());
            }
            Err(e) => Debug::error(&format!("could not read the scope stored under {}", self.key), Some(e.as_ref())),
        }
    }
}
