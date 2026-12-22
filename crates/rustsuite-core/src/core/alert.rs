use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicI32, Ordering};

/// One line of the suite's event log; `SuiteContext::alert` counts a repeat on the last one.
#[derive(Debug, Serialize, Deserialize)]
pub struct Alert {
    /// When it was raised, in epoch milliseconds.
    pub time: i64,
    pub tool: String,
    pub message: String,
    pub repeats: AtomicI32,
}

impl Alert {
    /// A missing tool reads "suite", a missing message "".
    pub fn new<'a>(tool: impl Into<Option<&'a str>>, message: impl Into<Option<&'a str>>) -> Alert {
        Alert {
            time: chrono::Utc::now().timestamp_millis(),
            tool: tool.into().unwrap_or("suite").to_string(),
            message: message.into().unwrap_or("").to_string(),
            repeats: AtomicI32::new(1),
        }
    }

    pub fn repeats(&self) -> i32 {
        self.repeats.load(Ordering::SeqCst)
    }
}
