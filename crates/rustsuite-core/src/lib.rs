//! The pure logic of RustSuite; no UI. Inside this crate write `std::`, never bare `core::`, which
//! the `core` module shadows.

pub mod agent;
pub mod browser;
pub mod core;
pub mod crawler;
pub mod intruder;
pub mod issues;
pub mod proxy;
pub mod repeater;
pub mod scanner;
pub mod target;
pub mod ui;
