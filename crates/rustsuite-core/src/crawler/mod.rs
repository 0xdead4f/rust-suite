//! The crawler: from one address on, it fetches the pages of a site and follows what they lead to. It is ported from ZAP's
//! spider (see `NOTICE.md`).

pub mod address;
mod crawl;
pub use crawl::*;
pub mod filter;
pub mod parse;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::ResourcePool;

/// The tool whose name its requests are recorded under.
pub const TOOL: &str = "crawler";

/// What tells two addresses apart that differ in their query only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Parameters {
    /// The path alone.
    IgnoreAll,
    /// Which parameters there are.
    IgnoreValues,
    /// Their values too.
    #[default]
    UseAll,
}

/// How to crawl. The defaults are ZAP's, but for `avoid_logout`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrawlOptions {
    /// How many links away from the start; 0 for any number.
    pub max_depth: u32,
    /// How many pages under one folder; 0 for any number.
    pub max_children: u32,
    /// 0 for no limit.
    pub max_minutes: u32,
    /// Larger pages are fetched but not read; 0 for no limit.
    pub max_page_bytes: usize,
    /// Submit the forms that are found, with made-up values.
    pub forms: bool,
    /// Those that POST too.
    pub post_forms: bool,
    /// Look for links in comments.
    pub comments: bool,
    pub robots: bool,
    pub sitemap: bool,
    pub svn: bool,
    pub git: bool,
    pub ds_store: bool,
    pub parameters: Parameters,
    /// Whether [`parameters`](Self::parameters) also goes for those in an OData path, as in `/Books(1)`.
    pub odata: bool,
    /// Parameters by which addresses never differ: names, or patterns of whole names, which see them in lower case too.
    pub irrelevant_parameters: Vec<String>,
    pub send_referer: bool,
    /// Send back the cookies the site sets.
    pub accept_cookies: bool,
    /// Leave alone what looks as if it signed the user out or in.
    pub avoid_logout: bool,
    /// Patterns of whole addresses not to fetch.
    pub exclude: Vec<String>,
    /// The name of the [`ResourcePool`] that says how many requests go at once, and how fast.
    pub pool: String,
}

impl Default for CrawlOptions {
    fn default() -> Self {
        CrawlOptions {
            max_depth: 5,
            max_children: 0,
            max_minutes: 0,
            max_page_bytes: 2_621_440,
            forms: true,
            post_forms: true,
            comments: true,
            robots: true,
            sitemap: true,
            svn: false,
            git: false,
            ds_store: false,
            parameters: Parameters::default(),
            odata: false,
            irrelevant_parameters: vec!["utm_.*".into()],
            send_referer: true,
            accept_cookies: true,
            avoid_logout: true,
            exclude: Vec::new(),
            pool: ResourcePool::DEFAULT_NAME.into(),
        }
    }
}

impl CrawlOptions {
    pub fn pool(&self) -> Arc<ResourcePool> {
        ResourcePool::by_name(&self.pool)
    }
}

/// A request that a page leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lead {
    pub method: String,
    /// Absolute, as `address::canonical` writes it.
    pub url: String,
    pub body: String,
}

impl Lead {
    pub fn get(url: impl Into<String>) -> Self {
        Lead { method: "GET".into(), url: url.into(), body: String::new() }
    }
}

/// Whether an address that was found is fetched, and why not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Where the crawl started, or looks without being led there, as at `robots.txt`.
    Seed,
    Fetch,
    /// Neither HTTP nor HTTPS.
    Protocol,
    /// On another host, or outside the suite's scope.
    OutOfScope,
    /// One of [`CrawlOptions::exclude`], or past [`CrawlOptions::max_children`].
    Excluded,
    Logout,
}

impl Verdict {
    pub fn name(self) -> &'static str {
        match self {
            Verdict::Seed => "Start",
            Verdict::Fetch => "In scope",
            Verdict::Protocol => "Other protocol",
            Verdict::OutOfScope => "Other host, or out of scope",
            Verdict::Excluded => "Excluded",
            Verdict::Logout => "Sign-in or sign-out",
        }
    }
}
