use super::Settings;

/// The settings that decide what a project keeps and what the proxy records.
pub struct ProjectOptions;

impl ProjectOptions {
    /// In KB; 0 means no cap.
    pub const BODY_CAP_KB: &'static str = "project.bodyCapKb";
    /// In MB. The oldest frames are dropped past this, when no project store holds them.
    pub const WS_MEMORY_MB: &'static str = "project.wsMemoryMb";
    pub const LOG_OUT_OF_SCOPE: &'static str = "proxy.logOutOfScope";
    /// When an item is added to scope: `ask`, `stop` (recording out-of-scope traffic) or `keep`.
    pub const OUT_OF_SCOPE_CHOICE: &'static str = "proxy.outOfScopeChoice";
    pub const SCOPE_ADVANCED: &'static str = "scope.advanced";

    pub const DEFAULT_WS_MEMORY_MB: i32 = 32;

    /// 0 means no cap.
    pub fn body_cap_bytes(s: &Settings) -> i32 {
        let kb = s.get_int(Self::BODY_CAP_KB, 0);
        if kb <= 0 { 0 } else { kb.wrapping_mul(1024) }
    }

    /// 0 means no cap.
    pub fn ws_memory_bytes(s: &Settings) -> i64 {
        let mb = s.get_int(Self::WS_MEMORY_MB, Self::DEFAULT_WS_MEMORY_MB);
        if mb <= 0 { 0 } else { mb as i64 * 1024 * 1024 }
    }

    pub fn log_out_of_scope(s: &Settings) -> bool {
        s.get_bool(Self::LOG_OUT_OF_SCOPE, true)
    }

    pub fn out_of_scope_choice(s: &Settings) -> String {
        s.get(Self::OUT_OF_SCOPE_CHOICE, "ask")
    }
}
