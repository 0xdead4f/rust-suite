//! The suite's shared services: messages, HTTP clients, settings, stores and scope.

/// Set by a release build.
pub const VERSION: &str = match option_env!("RUSTSUITE_VERSION") {
    Some(v) => v,
    None => "dev",
};
pub fn title() -> String {
    format!("RustSuite {VERSION}")
}

pub mod alert;
pub use alert::*;
pub mod bytes;
pub use bytes::*;
pub mod body_encoding;
pub use body_encoding::*;
pub mod copy_on_write_list;
pub use copy_on_write_list::*;
pub mod debug;
pub use debug::*;
pub mod http2_client;
pub use http2_client::*;
pub mod http_client;
pub use http_client::*;
pub mod http_message;
pub use http_message::*;
pub mod http_mode;
pub use http_mode::*;
pub mod http_service;
pub use http_service::*;
pub mod launch;
pub use launch::*;
pub mod log_entry;
pub use log_entry::*;
pub mod message_store;
pub use message_store::*;
pub mod migration;
pub use migration::*;
pub mod network_config;
pub use network_config::*;
pub mod os;
pub use os::Os;
pub mod param;
pub use param::*;
pub mod platform_auth;
pub use platform_auth::*;
pub mod project_object_filter;
pub use project_object_filter::*;
pub mod project_options;
pub use project_options::*;
pub mod project_store;
pub use project_store::*;
pub mod resource_pool;
pub use resource_pool::*;
pub mod scope;
pub use scope::*;
pub mod settings;
pub use settings::*;
pub mod stored_scope;
pub use stored_scope::*;
pub mod suite_context;
pub use suite_context::*;
pub mod tool_module;
pub use tool_module::*;
pub mod traffic_log;
pub use traffic_log::*;
pub mod upstream_proxy;
pub use upstream_proxy::*;
pub mod upstream_proxy_manager;
pub use upstream_proxy_manager::*;
pub mod web_socket_message;
pub use web_socket_message::*;
pub mod web_socket_store;
pub use web_socket_store::*;
pub mod java_regex;
pub use java_regex::*;
pub mod text;
pub use text::*;
pub mod java_pattern;
pub use java_pattern::*;
