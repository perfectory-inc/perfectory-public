//! How the browser sessions of 법원경매 are opened.

use std::time::Duration;

/// What the pool needs from the contract.
#[derive(Clone, Debug)]
pub struct BrowserSessionConfig {
    /// The site's origin, without a trailing slash.
    pub base_url: String,
    /// The browser profile name, as `wreq-util` spells it (`chrome_149`).
    pub browser_profile: String,
    /// How many sessions run side by side.
    pub pool_size: usize,
    /// The page whose GET opens a session.
    pub opening_path: String,
    /// The time one request may take.
    pub request_timeout: Duration,
}
