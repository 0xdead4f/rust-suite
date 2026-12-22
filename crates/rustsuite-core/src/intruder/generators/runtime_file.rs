use crate::intruder::payload_generator::{CAP_USIZE, PayloadGenerator, read_file_lines};
use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::path::PathBuf;

/// Payloads from a file, one per line.
#[derive(Clone)]
pub struct RuntimeFileGenerator {
    pub path: Option<PathBuf>,
    /// -1 when unread or unreadable.
    lines: i32,
}

impl Default for RuntimeFileGenerator {
    fn default() -> Self {
        RuntimeFileGenerator { path: None, lines: -1 }
    }
}

impl RuntimeFileGenerator {
    /// Returns the label the panel shows beneath.
    pub fn count_lines(&mut self) -> String {
        match self.path.as_ref().map(|p| read_file_lines(p)) {
            Some(Ok(v)) => {
                self.lines = v.len() as i32;
                format!("{} lines", self.lines)
            }
            _ => {
                self.lines = -1;
                "Could not read file".to_string()
            }
        }
    }
}

impl PayloadGenerator for RuntimeFileGenerator {
    fn label(&self) -> &'static str {
        " runtime file"
    }

    fn generate(&self) -> Vec<String> {
        let Some(file) = self.path.as_ref().and_then(|p| File::open(p).ok()) else { return Vec::new() };
        // Split as `read_file_lines` does, reading no further than the cap.
        BufReader::new(file)
            .split(b'\n')
            .map_while(Result::ok)
            .flat_map(|l| {
                let l = String::from_utf8_lossy(&l);
                l.strip_suffix('\r').unwrap_or(&l).split('\r').map(str::to_string).collect::<Vec<_>>()
            })
            .take(CAP_USIZE)
            .collect()
    }

    fn count(&self) -> i32 {
        self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_are_the_lines_of_the_file() {
        let path = std::env::temp_dir().join(format!("runtime-file-{}.txt", std::process::id()));
        std::fs::write(&path, b"a\r\nb\rc\n\nd\xe9\r\r\ne").unwrap();
        let payloads = RuntimeFileGenerator { path: Some(path.clone()), lines: -1 }.generate();
        assert_eq!(payloads, read_file_lines(&path).unwrap());
        assert_eq!(payloads.len(), 7);
        std::fs::remove_file(&path).unwrap();
    }
}
