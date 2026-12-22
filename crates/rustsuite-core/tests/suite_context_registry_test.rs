use rustsuite_core::core::{Alert, AlertListener, HttpMessage, HttpService, LogEntry, ScopeListener, Settings, SiteMapListener, SuiteContext, ToolModule};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

struct Named(String);

impl ToolModule for Named {
    fn name(&self) -> String {
        self.0.clone()
    }
}

fn tool(name: &str) -> Arc<dyn ToolModule> {
    Arc::new(Named(name.to_string()))
}

fn context() -> Arc<SuiteContext> {
    let _ = Settings::in_memory();
    SuiteContext::new()
}

fn entry() -> Arc<LogEntry> {
    Arc::new(LogEntry::new("proxy", HttpService::new("example.com", 443, true), HttpMessage::new(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n".to_vec())))
}

#[test]
fn a_tool_entered_twice_is_entered_once() {
    let ctx = context();
    let a = tool("a");
    ctx.register_tool(Arc::clone(&a));
    ctx.register_tool(Arc::clone(&a));
    assert_eq!(ctx.tools().len(), 1, "entered once");
}

#[test]
fn the_list_of_tools_is_safe_to_walk_while_another_thread_changes_it() {
    let ctx = context();
    ctx.register_tool(tool("a"));
    let walking = Arc::clone(&ctx);
    let walker = std::thread::Builder::new()
        .name("registry-walker".into())
        .spawn(move || {
            for _ in 0..2000 {
                for t in walking.tools().iter() {
                    assert!(!t.name().is_empty(), "a name");
                }
            }
        })
        .unwrap();
    for i in 0..2000 {
        ctx.register_tool(tool(&format!("t{i}")));
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while !walker.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(walker.is_finished(), "the walk finished");
    assert!(walker.join().is_ok(), "no failure while walking the list");
}

#[test]
fn every_kind_of_listener_can_be_taken_away() {
    let ctx = context();
    let calls = Arc::new(AtomicI32::new(0));
    let counter = || {
        let c = Arc::clone(&calls);
        move || {
            c.fetch_add(1, Ordering::SeqCst);
        }
    };
    let (c1, c2, c3) = (counter(), counter(), counter());
    let alert: Arc<dyn AlertListener> = Arc::new(move |_: &Arc<Alert>| c1());
    let site_map: Arc<dyn SiteMapListener> = Arc::new(move |_: &Arc<LogEntry>| c2());
    let scope: Arc<dyn ScopeListener> = Arc::new(c3);
    ctx.add_alert_listener(Arc::clone(&alert));
    ctx.add_site_map_listener(Arc::clone(&site_map));
    ctx.add_scope_listener(Arc::clone(&scope));
    ctx.remove_alert_listener(&alert);
    ctx.remove_site_map_listener(&site_map);
    ctx.remove_scope_listener(&scope);
    ctx.alert("suite", "an event");
    ctx.site_map_changed(&entry());
    ctx.scope_changed();
    assert_eq!(calls.load(Ordering::SeqCst), 0, "a listener taken away is not called");
}

#[test]
fn sinks_keep_their_order_and_a_name_registers_once() {
    let ctx = context();
    let none = || Arc::new(|_: Option<&HttpService>, _: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {});
    ctx.register_sink("first", none());
    ctx.register_sink("second", none());
    ctx.register_sink("first", none());
    assert_eq!(ctx.sink_names().join(","), "first,second", "registration order, a name once");
}
