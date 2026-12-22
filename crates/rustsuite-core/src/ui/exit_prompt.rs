//! The question asked before the application closes. The view draws it over the main window, never
//! as a window of its own, which a desktop may leave underneath where nobody can see it.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitQuestion {
    pub heading: String,
    /// What agreeing costs, as a sentence.
    pub risk: String,
    pub yes: String,
    pub yes_tip: String,
    pub no_tip: String,
}

pub struct ExitPrompt;

impl ExitPrompt {
    pub const CANCEL: &'static str = "Cancel";
    pub const SCRIM_ALPHA: u8 = 110;

    /// Empty when nothing would be lost and the application can simply close.
    pub fn risk(unsaved_data: bool) -> String {
        if unsaved_data { "This project is not saved to a file, so its contents will be lost." } else { "" }.to_string()
    }

    pub fn exit_question(risk: &str) -> ExitQuestion {
        ExitQuestion {
            heading: "Exit RustSuite?".to_string(),
            risk: risk.to_string(),
            yes: "Exit".to_string(),
            yes_tip: "Close RustSuite".to_string(),
            no_tip: "Keep RustSuite open".to_string(),
        }
    }
}
