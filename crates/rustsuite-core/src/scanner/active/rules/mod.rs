//! The active rules, each in its own file. [`RULES`] gathers them.

mod crlf_injection;
mod external_redirect;
mod format_string;
mod path_traversal;
mod remote_os_command;
mod server_side_code_injection;
mod sql_injection;
mod util;
mod xss;

use super::Rule;

/// Every active rule. [`super::RULES`] sorts them by id.
pub static RULES: &[&Rule] = &[
    &path_traversal::RULE,
    &external_redirect::RULE,
    &format_string::RULE,
    &crlf_injection::RULE,
    &sql_injection::RULE,
    &remote_os_command::RULE,
    &server_side_code_injection::RULE,
    &xss::RULE,
];
