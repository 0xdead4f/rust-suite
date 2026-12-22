//! Project > Project size: where the bytes go. The rows are the session uncompressed; the project
//! file packs large messages and adds an index record for each item.

use super::file_name;
use crate::core::{HttpMessage, SuiteContext};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSizeRow {
    pub what: String,
    pub count: i32,
    pub header_bytes: i64,
    pub body_bytes: i64,
}

impl ProjectSizeRow {
    pub fn total(&self) -> i64 {
        self.header_bytes + self.body_bytes
    }
}

pub struct ProjectSizeDialog;

impl ProjectSizeDialog {
    pub const TITLE: &'static str = "Project size";
    pub const COLUMNS: [&'static str; 5] = ["What", "Items", "Headers", "Bodies", "Total"];
    pub const WIDTHS: [i32; 5] = [160, 70, 90, 90, 90];

    pub fn rows(ctx: &SuiteContext) -> Vec<ProjectSizeRow> {
        let mut by_tool: Vec<(String, [i64; 3])> = Vec::new(); // count, headers, bodies
        for e in ctx.store().all() {
            let at = match by_tool.iter().position(|(k, _)| k == e.tool()) {
                Some(i) => i,
                None => {
                    by_tool.push((e.tool().to_string(), [0; 3]));
                    by_tool.len() - 1
                }
            };
            let t = &mut by_tool[at].1;
            t[0] += 1;
            // From the index: no body is loaded back from disk.
            t[1] += e.request_header_bytes() as i64;
            t[2] += e.request_body_bytes() as i64;
            t[1] += e.response_header_bytes() as i64;
            t[2] += e.response_body_bytes() as i64;
            if let Some(o) = e.original_response() {
                add(t, &o);
            }
        }
        by_tool.into_iter().map(|(tool, t)| ProjectSizeRow { what: format!("{tool} history"), count: t[0] as i32, header_bytes: t[1], body_bytes: t[2] }).collect()
    }

    pub fn human(bytes: i64) -> String {
        if bytes < 1024 {
            return format!("{bytes} B");
        }
        if bytes < 1024 * 1024 {
            return format!("{:.1} KB", bytes as f64 / 1024.0);
        }
        if bytes < 1024 * 1024 * 1024 {
            return format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0));
        }
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }

    pub fn cells(r: &ProjectSizeRow) -> [String; 5] {
        [r.what.clone(), r.count.to_string(), Self::human(r.header_bytes), Self::human(r.body_bytes), Self::human(r.total())]
    }

    pub fn note(ctx: &SuiteContext, rows: &[ProjectSizeRow]) -> String {
        let total: i64 = rows.iter().map(ProjectSizeRow::total).sum();
        let file_line = match ctx.project_file() {
            None => "This session has not been saved as a project.".to_string(),
            Some(f) => {
                let size = std::fs::metadata(&f).map_or(0, |m| m.len() as i64);
                let packed = if size < total { " The file is compressed." } else { "" };
                format!("Project file: {}, {} on disk.{packed} To reduce the size, save a copy with in-scope items only or with fewer tools.", file_name(&f), Self::human(size))
            }
        };
        format!("In memory, uncompressed: {}. {file_line}", Self::human(total))
    }
}

fn add(t: &mut [i64; 3], m: &HttpMessage) {
    t[1] += m.body_offset() as i64;
    t[2] += (m.length() - m.body_offset()) as i64;
}
