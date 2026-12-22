//! A change that needs the application started again: the text size, the scale, the theme. It is
//! asked for first and says what it costs; refused, the setting stays as it was.

use super::{ExitQuestion, Main, StateIO, absolute};
use crate::core::SuiteContext;
use std::path::Path;

pub struct Restart;

impl Restart {
    /// What the restart means for the work that is open.
    pub fn cost(change: &str, temporary: bool, has_contents: bool) -> String {
        let mut b = format!("RustSuite restarts to apply {change}.");
        if !temporary {
            b.push_str(" The project is saved first and opened again.");
        } else if has_contents {
            b.push_str(" This project is temporary and not saved to a file, so its contents will be lost.");
        } else {
            b.push_str(" It comes back with a new temporary project.");
        }
        b
    }

    /// The flags the application was started with, and the project file.
    pub fn arguments(launched: &[String], project: Option<&Path>) -> Vec<String> {
        let mut out: Vec<String> = launched.iter().filter(|a| !StateIO::is_project_name(a)).cloned().collect();
        if let Some(p) = project {
            out.push(absolute(p).to_string_lossy().into_owned());
        }
        out
    }

    pub fn arguments_for(ctx: &SuiteContext) -> Vec<String> {
        Self::arguments(&Main::launch_args(), ctx.project_file().as_deref())
    }

    /// `change` reads like "the new text size".
    pub fn question(ctx: &SuiteContext, change: &str) -> ExitQuestion {
        let temporary = ctx.project_file().is_none();
        let contents = ctx.has_contents();
        ExitQuestion {
            heading: "Restart RustSuite?".to_string(),
            risk: Self::cost(change, temporary, contents),
            yes: "Restart".to_string(),
            yes_tip: "Apply the change and start RustSuite again".to_string(),
            no_tip: "Leave the setting as it is".to_string(),
        }
    }
}
