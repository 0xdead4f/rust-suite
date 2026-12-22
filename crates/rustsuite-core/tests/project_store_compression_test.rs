use rustsuite_core::core::ProjectStore;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Written {
    dir: PathBuf,
    file: PathBuf,
    page: Vec<u8>,
    small: Vec<u8>,
    off_page: i64,
    off_small: i64,
    size: i64,
    first: bool,
    again: bool,
    changed: bool,
    dead: i64,
}

impl Drop for Written {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn write() -> Written {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!("ostest-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("p.rsuite");
    let page = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n{}", "<p>the same paragraph again</p>\n".repeat(2000)).into_bytes();
    let small = b"GET / HTTP/1.1\r\n\r\n".to_vec();
    let snap = format!("settings {}", "issue text ".repeat(5000)).into_bytes();
    let s = ProjectStore::new(&file, 0).unwrap();
    let off_page = s.append(ProjectStore::BODY, &page).unwrap();
    let off_small = s.append(ProjectStore::BODY, &small).unwrap();
    let size = s.size();
    let first = s.append_snapshot(&snap).unwrap();
    let again = s.append_snapshot(&snap.clone()).unwrap();
    let changed = s.append_snapshot(b"changed").unwrap();
    let dead = s.dead_snapshot_bytes();
    s.sync().unwrap();
    s.close().unwrap();
    Written { dir, file, page, small, off_page, off_small, size, first, again, changed, dead }
}

#[test]
fn a_text_body_takes_far_less_room_than_its_length() {
    let w = write();
    assert!(w.size < w.page.len() as i64 / 5, "stored {} bytes for {}", w.size, w.page.len());
}

#[test]
fn an_unchanged_snapshot_is_written_once() {
    let w = write();
    assert!(w.first, "the first is written");
    assert!(!w.again, "the same again is not");
    assert!(w.changed, "a changed one is");
    assert!(w.dead > 0, "the replaced one is counted as dead space");
}

#[test]
fn everything_reads_back_as_it_was_written() {
    let w = write();
    let s = ProjectStore::new(&w.file, 0).unwrap();
    let mut last_snap: Option<Vec<u8>> = None;
    let mut bodies = 0;
    s.scan(Some(&mut |kind, _off, data| {
        if kind == ProjectStore::SNAPSHOT {
            last_snap = data;
        }
        if kind == ProjectStore::BODY {
            bodies += 1;
        }
    }))
    .unwrap();
    let got_page = s.read_body(w.off_page, w.page.len()).unwrap();
    let got_small = s.read_body(w.off_small, w.small.len()).unwrap();
    assert!(got_page == w.page, "the compressed body");
    assert_eq!(got_small, w.small, "the small body, kept plain");
    assert_eq!(bodies, 2, "both bodies are seen when the file is opened");
    assert_eq!(String::from_utf8(last_snap.unwrap()).unwrap(), "changed", "the latest snapshot");
    s.close().unwrap();
}
