use rustsuite_core::core::{HttpMessage, HttpService, LogEntry, MessageStoreListener, Settings, TrafficLog};
use std::path::Path;
use std::sync::Arc;

fn read(f: &Path) -> String {
    std::fs::read_to_string(f).unwrap_or_default()
}

#[test]
fn each_box_logs_its_own_tool_and_kind_and_all_tools_logs_everything() {
    let dir = std::env::temp_dir().join(format!("ot-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (proxy_req, all_resp, off) = (dir.join("proxy-req.log"), dir.join("all-resp.log"), dir.join("off.log"));
    let s = Arc::new(Settings::in_memory());
    s.set(&TrafficLog::key("proxy", false), "true");
    s.set(&TrafficLog::file_key("proxy", false), &proxy_req.to_string_lossy());
    s.set(&TrafficLog::key("all-tools", true), "true");
    s.set(&TrafficLog::file_key("all-tools", true), &all_resp.to_string_lossy());
    s.set(&TrafficLog::file_key("repeater", false), &off.to_string_lossy()); // a file but no tick
    let log = TrafficLog::new(Arc::clone(&s));

    let svc = HttpService::new("example.test", 443, true);
    let via_proxy = Arc::new(LogEntry::new("proxy", svc.clone(), HttpMessage::new(b"GET /p HTTP/1.1\r\nHost: example.test\r\n\r\n".to_vec())));
    log.entry_added(&via_proxy); // the request arrives first
    via_proxy.set_response(HttpMessage::new(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\npp".to_vec()));
    log.entry_updated(&via_proxy); // then its response
    log.entry_updated(&via_proxy); // a later update writes nothing more
    let via_repeater = Arc::new(LogEntry::new("repeater", svc, HttpMessage::new(b"GET /r HTTP/1.1\r\nHost: example.test\r\n\r\n".to_vec())));
    via_repeater.set_response(HttpMessage::new(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()));
    log.entry_added(&via_repeater);
    log.flush();

    let (pr, ar) = (read(&proxy_req), read(&all_resp));
    assert!(pr.contains("GET /p HTTP/1.1") && pr.contains("https://example.test"), "the proxy request and its target are logged");
    assert!(!pr.contains("GET /r") && !pr.contains("200 OK"), "and nothing else is in that file");
    assert!(ar.contains("200 OK") && ar.contains("404 Not Found"), "All tools has both responses");
    assert_eq!(ar.find("200 OK"), ar.rfind("200 OK"), "each once");
    assert!(!off.exists(), "a box that is not ticked writes no file");
    let _ = std::fs::remove_dir_all(&dir);
}
