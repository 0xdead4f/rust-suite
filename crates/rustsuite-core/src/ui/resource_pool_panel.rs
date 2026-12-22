//! The resource pool chooser of an Intruder attack: the pool table, and the new pool the form
//! describes.

use std::sync::Arc;

use crate::core::{DelayMode, ResourcePool};

pub const POOL_COLUMNS: [&str; 7] = ["Selected", "Resource pool", "Concurrent requests", "Request delay", "Random delay", "Delay increment", "Auto throttle"];
pub const POOL_WIDTHS: [f32; 7] = [58.0, 136.0, 116.0, 84.0, 92.0, 104.0, 96.0];

pub fn pool_intro(what: &str) -> String {
    format!("Specify the resource pool in which the {what} will be run. Resource pools are used to manage the usage of system resources across multiple tasks.")
}

/// At least 0, or `fallback` when it is not a number.
pub fn pool_value(text: &str, fallback: i32) -> i32 {
    text.trim().parse::<i32>().map_or(fallback, |v| v.max(0))
}

/// The text columns 1 to 6.
pub fn pool_cells(p: &ResourcePool) -> [String; 6] {
    [
        p.name(),
        if p.limit_concurrent() { p.concurrent().to_string() } else { "Unlimited".to_string() },
        p.request_delay_text(),
        p.random_delay_text(),
        p.delay_increment_text(),
        p.auto_throttle_text(),
    ]
}

/// The default pool when no row is selected.
pub fn existing_pool(row: Option<usize>) -> Arc<ResourcePool> {
    let all = ResourcePool::all();
    match row.and_then(|r| all.get(r)) {
        Some(p) => Arc::clone(p),
        None => ResourcePool::by_name(ResourcePool::DEFAULT_NAME),
    }
}

/// The first pool's when no row is selected.
pub fn existing_concurrency(row: Option<usize>) -> i32 {
    let all = ResourcePool::all();
    row.and_then(|r| all.get(r)).or_else(|| all.first()).map_or(50, |p| p.effective_concurrent())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewPoolForm {
    pub name: String,
    pub limit_concurrent: bool,
    pub concurrent: String,
    pub delay_on: bool,
    pub delay_ms: String,
    pub delay_mode: DelayMode,
    pub increment_ms: String,
    pub throttle_on: bool,
    pub throttle_429: bool,
    pub throttle_503: bool,
    pub throttle_other: bool,
    pub other_codes: String,
}

impl NewPoolForm {
    /// Not yet registered. A count that is not a number is 10.
    pub fn build(&self) -> ResourcePool {
        let p = ResourcePool::new(self.name.trim());
        p.set_limit_concurrent(self.limit_concurrent);
        p.set_concurrent(pool_value(&self.concurrent, 10).max(1));
        p.set_delay_on(self.delay_on);
        p.set_delay_ms(pool_value(&self.delay_ms, 0));
        p.set_delay_mode(self.delay_mode);
        p.set_increment_ms(pool_value(&self.increment_ms, 0));
        p.set_throttle_on(self.throttle_on);
        p.set_throttle_429(self.throttle_429);
        p.set_throttle_503(self.throttle_503);
        p.set_throttle_other(Some(if self.throttle_other { self.other_codes.trim() } else { "" }));
        p
    }

    /// 50 when unlimited.
    pub fn concurrency(&self) -> i32 {
        if self.limit_concurrent { pool_value(&self.concurrent, 10).max(1) } else { 50 }
    }
}

/// Registers the pool (a blank name becomes "Resource pool", a name in use gets " 2", " 3", ...)
/// and returns the row it now has.
pub fn create_pool(form: &NewPoolForm) -> (Arc<ResourcePool>, Option<usize>) {
    let p = Arc::new(form.build());
    ResourcePool::add(Arc::clone(&p));
    let row = ResourcePool::all().iter().position(|x| Arc::ptr_eq(x, &p));
    (p, row)
}
