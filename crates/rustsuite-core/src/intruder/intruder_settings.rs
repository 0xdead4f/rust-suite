//! Intruder's settings keys and defaults.

pub struct IntruderSettings;

impl IntruderSettings {
    pub const REDIRECTS_KEY: &'static str = "intruder.followRedirects";
    /// `right` or `left`.
    pub const SIDE_POSITION: &'static str = "intruder.side.position";
    /// `auto` or `collapsed`.
    pub const SIDE_MODE: &'static str = "intruder.side.mode";
    /// What Auto does to a parameter's value: `replace` or `append`.
    pub const AUTO_PLACE: &'static str = "intruder.autoPlace";
    /// What a new tab starts with: `default`, `first` or `last`.
    pub const NEW_TAB: &'static str = "intruder.newTab";
    /// `background`, `delete` or `ask`.
    pub const CLOSE_RUNNING: &'static str = "intruder.close.running";
    /// `save`, `memory`, `delete` or `ask`.
    pub const CLOSE_FINISHED: &'static str = "intruder.close.finished";
    /// `builtin` or `custom`.
    pub const LISTS: &'static str = "intruder.lists";
    pub const LISTS_DIR: &'static str = "intruder.lists.dir";
}
