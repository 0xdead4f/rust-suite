//! The Settings window's logic: the page tree and its filters, where a category lands, and what
//! the menus restore, load and save. The panes are the view's.

use super::state_io::panic_text;
use super::{Kind, Properties, StateIO};
use crate::core::{Settings, SuiteContext};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// One page in the tree. Java `SettingsDialog.Page`; its pane is the view's to build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsDialogPage {
    pub section: &'static str,
    pub name: &'static str,
    /// The category whose registered pane the page shows; `None` for a page built from the shared
    /// settings pages.
    pub registered: Option<&'static str>,
}

impl SettingsDialogPage {
    pub fn path(&self) -> String {
        format!("{} > {}", self.section, self.name)
    }
}

const fn page(section: &'static str, name: &'static str) -> SettingsDialogPage {
    SettingsDialogPage { section, name, registered: None }
}

const fn hosted(section: &'static str, name: &'static str, category: &'static str) -> SettingsDialogPage {
    SettingsDialogPage { section, name, registered: Some(category) }
}

pub struct SettingsDialog;

impl SettingsDialog {
    pub const TITLE: &'static str = "Settings";
    pub const MANAGE: &'static str = "Manage global settings";

    /// Section and page, in display order.
    pub const PAGES: [SettingsDialogPage; 25] = [
        hosted("Tools", "Proxy", "Proxy"),
        hosted("Tools", "Intruder", "Intruder"),
        hosted("Tools", "Repeater", "Repeater"),
        page("Tools", "Browser"),
        hosted("AI Agent", "Models", "AI Agent > Models"),
        hosted("AI Agent", "Prompt", "AI Agent > Prompt"),
        hosted("AI Agent", "Tools", "AI Agent > Tools"),
        hosted("AI Agent", "Subagents", "AI Agent > Subagents"),
        hosted("AI Agent", "MCP", "AI Agent > MCP"),
        hosted("AI Agent", "Skills", "AI Agent > Skills"),
        page("Project", "Scope"),
        page("Project", "Resource pools"),
        page("Project", "Automatic backup"),
        page("Project", "Logging"),
        page("Network", "Connections"),
        page("Network", "DNS"),
        page("Network", "TLS"),
        page("Network", "HTTP"),
        page("User interface", "Side panel"),
        page("User interface", "Message editor"),
        page("User interface", "Hotkeys"),
        page("User interface", "Display"),
        page("Suite", "Temporary files location"),
        page("Suite", "Startup behavior"),
        page("Suite", "Shutdown behavior"),
    ];

    pub fn not_registered(category: &str) -> String {
        format!("No settings registered for {category}.")
    }

    /// Where a category name lands in the tree; older names included.
    pub fn path_for(category: Option<&str>) -> String {
        let Some(category) = category else { return "Tools > Proxy".to_string() };
        match category {
            "General" => "User interface > Display".to_string(),
            "Proxy" | "Intruder" | "Repeater" | "Browser" => format!("Tools > {category}"),
            "AI Agent" => "AI Agent > Models".to_string(),
            "Project" => "Project > Logging".to_string(),
            "Scope" => "Project > Scope".to_string(),
            "Tasks" | "Resource pools" => "Project > Resource pools".to_string(),
            "Suite" => "Suite > Startup behavior".to_string(),
            _ if category.contains(" > ") => category.to_string(),
            _ => "Tools > Proxy".to_string(),
        }
    }

    /// The page for a tool name or a "Section > Page" path; `None` when that names no page.
    pub fn go_path(category: Option<&str>) -> Option<String> {
        let path = Self::path_for(category);
        Self::PAGES.iter().any(|p| p.path() == path).then_some(path)
    }

    /// Build every settings page and return the failures: one that fails on construction would
    /// otherwise be noticed only by someone clicking its entry in the tree.
    pub fn build_every_page(mut build: impl FnMut(&SettingsDialogPage) -> Result<bool, String>) -> Vec<String> {
        let mut failures = Vec::new();
        for p in &Self::PAGES {
            match catch_unwind(AssertUnwindSafe(|| build(p))) {
                Ok(Ok(true)) => {}
                Ok(Ok(false)) => failures.push(format!("{}: built nothing", p.path())),
                Ok(Err(e)) => failures.push(format!("{}: {e}", p.path())),
                Err(panic) => failures.push(format!("{}: {}", p.path(), panic_text(&*panic))),
            }
        }
        failures
    }

    /// Whether a page belongs under the User or Project pill. `built` is the kinds of the page
    /// when it has been built and holds settings pages; a page not built yet is classed by its
    /// section, as the reference does.
    pub fn matches_kind(p: &SettingsDialogPage, want: Kind, built: Option<&[Kind]>) -> bool {
        if let Some(kinds) = built {
            return kinds.is_empty() || kinds.contains(&want) || kinds.contains(&Kind::Both);
        }
        match p.section {
            "AI Agent" | "User interface" | "Suite" => want == Kind::User,
            "Project" => want == Kind::Project || p.name == "Automatic backup",
            _ => true, // Tools and Network mix both kinds
        }
    }

    /// The pages whose name or section holds the search, of the kind wanted (`None` for All), under
    /// their sections.
    pub fn tree(query: &str, want: Option<Kind>, built: impl Fn(&SettingsDialogPage) -> Option<Vec<Kind>>) -> Vec<(&'static str, Vec<SettingsDialogPage>)> {
        let q = query.trim().to_lowercase();
        let mut out: Vec<(&'static str, Vec<SettingsDialogPage>)> = Vec::new();
        for p in Self::PAGES {
            if !q.is_empty() && !p.name.to_lowercase().contains(&q) && !p.section.to_lowercase().contains(&q) {
                continue;
            }
            if let Some(want) = want
                && !Self::matches_kind(&p, want, built(&p).as_deref())
            {
                continue;
            }
            match out.iter_mut().find(|(s, _)| *s == p.section) {
                Some((_, pages)) => pages.push(p),
                None => out.push((p.section, vec![p])),
            }
        }
        out
    }

    /// The text of the box titled "Restore defaults", after `n` pages were restored. `kept` are the
    /// blocks of those pages that have no defaults to go back to.
    pub fn restored(n: usize, kept: &[String]) -> String {
        if n == 0 {
            return "Open a page first. Only pages viewed in this window can be restored here.".to_string();
        }
        let kept = if kept.is_empty() { String::new() } else { format!("\nLeft as they are: {}.", kept.join(", ")) };
        format!("Restored defaults for {n} page(s).{kept}")
    }

    /// `kind` is "user" or "project".
    pub fn suggested_file(kind: &str) -> String {
        format!("rustsuite-{kind}-settings.properties")
    }

    /// The mark of this installation is neither saved nor loaded: whoever has it is trusted. Nor is
    /// what [stays here](StateIO::stays_here).
    pub fn save(ctx: &SuiteContext, file: &Path, kind: &str) -> Result<(), String> {
        let mut p = Properties::new();
        let mut all = ctx.settings().snapshot();
        all.retain(|(k, _)| k != StateIO::INSTALL_ID && !StateIO::stays_here(k));
        p.put_all(&all);
        std::fs::write(file, p.store(Some(&format!("RustSuite {kind} settings")))).map_err(|e| format!("Could not save: {e}"))
    }

    /// Returns how many settings the file held, as the text to show.
    pub fn load(ctx: &SuiteContext, file: &Path) -> Result<String, String> {
        let p = std::fs::read_to_string(file).and_then(|text| Properties::load(&text)).map_err(|e| format!("Could not load: {e}"))?;
        let mut keys = p.string_property_names();
        keys.retain(|k| k != StateIO::INSTALL_ID && !StateIO::stays_here(k));
        // The switches first: they say whether the values of their blocks are the project's.
        keys.sort_by_key(|k| !Settings::is_switch(k));
        for k in &keys {
            ctx.settings().set(k, p.get_property(k).unwrap_or_default());
        }
        Ok(format!("Loaded {} setting(s). Reopen Settings to see them.", keys.len()))
    }

    /// `font_growth` is how far the interface font is above the smallest, in points.
    pub fn left_width(font_growth: i32) -> i32 {
        342 + (5.5 * font_growth as f32).round() as i32
    }

    pub fn window_size(screen_width: i32, screen_height: i32, font_growth: i32) -> (i32, i32) {
        (screen_width.min(1231 + 97 * font_growth), screen_height.min(800 + 50 * font_growth))
    }
}
