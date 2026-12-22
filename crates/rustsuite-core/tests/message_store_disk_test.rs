use rustsuite_core::core::{Bytes, HttpMessage, HttpService, LogEntry, MessageStore, ProjectStore};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn svc() -> HttpService {
    HttpService::new("example.com", 80, false)
}

fn entry(tool: &str, target: &str, ct: &str, body: &str) -> Arc<LogEntry> {
    let e = LogEntry::new(tool, svc(), HttpMessage::new(Bytes::bytes(&format!("GET {target} HTTP/1.1\r\nHost: example.com\r\n\r\n"))));
    e.set_response(HttpMessage::new(Bytes::bytes(&format!("HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nSet-Cookie: sid=abc; Path=/\r\n\r\n{body}"))));
    Arc::new(e)
}

fn await_offload(e: &LogEntry) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !e.offloaded() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("{tag}{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_offloaded_entry_keeps_every_column_and_reloads_its_bytes_exactly() {
    let dir = TempDir::new("mstore-cols-");
    let store = MessageStore::new();
    store.use_disk_store(&dir.0);
    let e = entry("proxy", "/app/page.html?q=1", "text/html", "<html><head><title>Hi there</title></head>x</html>");
    let req_raw = e.request().unwrap().raw().to_vec();
    let resp_raw = e.response().unwrap().raw().to_vec();
    store.add(&e);
    await_offload(&e);

    assert!(e.offloaded(), "the entry's bodies moved to disk");
    assert_eq!(e.method(), "GET", "method from the index");
    assert_eq!(e.path_and_query(), "/app/page.html?q=1", "path and query from the index");
    assert_eq!(e.request_path(), "/app/page.html", "site-map path from the index");
    assert_eq!(e.request_query(), "q=1", "site-map query from the index");
    assert!(e.has_parameters(), "a query parameter is still reported");
    assert_eq!(e.file_extension(), "html", "extension from the index");
    assert_eq!(e.status(), 200, "status from the index");
    assert_eq!(e.mime_type(), "HTML", "MIME from the index");
    assert_eq!(e.title(), "Hi there", "title from the index");
    assert_eq!(e.cookies(), "sid", "cookie name from the index");
    assert!(e.has_response(), "a response is reported present");
    assert_eq!(e.response_len(), resp_raw.len(), "response length from the index");
    assert_eq!(e.url(), "http://example.com/app/page.html?q=1", "URL from the index");

    assert_eq!(e.request().unwrap().raw(), &req_raw[..], "request reloads byte-exact");
    assert_eq!(e.response().unwrap().raw(), &resp_raw[..], "response reloads byte-exact");
    store.close_store();
}

#[test]
fn the_size_breakdown_is_served_from_the_index_not_the_bodies() {
    let dir = TempDir::new("mstore-size-");
    let store = MessageStore::new();
    store.use_disk_store(&dir.0);
    let e = entry("proxy", "/a", "application/json", "{\"k\":\"vvvvvvvvvv\"}");
    let req_hdr = e.request().unwrap().body_offset();
    let resp_hdr = e.response().unwrap().body_offset();
    let resp_body = e.response().unwrap().length() - resp_hdr;
    store.add(&e);
    await_offload(&e);
    assert_eq!(e.request_header_bytes(), req_hdr, "request header bytes from the index");
    assert_eq!(e.response_header_bytes(), resp_hdr, "response header bytes from the index");
    assert_eq!(e.response_body_bytes(), resp_body, "response body bytes from the index");
    store.close_store();
}

#[test]
fn the_pre_modification_original_response_offloads_and_reloads() {
    let dir = TempDir::new("mstore-orig-");
    let store = MessageStore::new();
    store.use_disk_store(&dir.0);
    let e = entry("proxy", "/x", "text/html", "modified body");
    let orig = HttpMessage::new(Bytes::bytes("HTTP/1.1 200 OK\r\nServer: real\r\nSecret: keep\r\n\r\nthe original body"));
    let orig_raw = orig.raw().to_vec();
    e.set_original_response(orig);
    store.add(&e);
    await_offload(&e);
    assert_eq!(e.original_response().unwrap().raw(), &orig_raw[..], "the original reloads byte-exact");
    store.close_store();
}

#[test]
fn a_save_copy_carries_the_bodies_back_from_disk() {
    let dir = TempDir::new("mstore-save-");
    let store = MessageStore::new();
    store.use_disk_store(&dir.0);
    let e = entry("proxy", "/x", "application/json", "{\"a\":1}");
    let req_raw = e.request().unwrap().raw().to_vec();
    let resp_raw = e.response().unwrap().raw().to_vec();
    store.add(&e);
    await_offload(&e);
    let target = Arc::new(ProjectStore::new(dir.0.join("copy.rsuite"), 1024 * 1024).unwrap());
    let (m, whole) = e.written_to(&target, 0).unwrap();
    assert!(whole);
    assert_eq!(m.request().unwrap().raw(), &req_raw[..], "save copy holds the full request");
    assert_eq!(m.response().unwrap().raw(), &resp_raw[..], "save copy holds the full response");
    store.close_store();
}
