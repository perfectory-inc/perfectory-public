//! The browser sessions of a build without the browser ([`crate::court_auction_browser`]): there are none, and who asks for
//! them is told so before the site is asked anything.

use async_trait::async_trait;
use collection_application::{
    CourtAuctionSessions, SessionRecord, SessionTicket, SiteReply, SiteRequest, TransportError,
};

use crate::BrowserSessionConfig;

/// No pool: none is ever made.
pub enum BrowserSessionPool {}

impl BrowserSessionPool {
    /// # Errors
    /// Always: this build has no browser.
    pub fn new(_: BrowserSessionConfig) -> Result<Self, TransportError> {
        Err(TransportError(
            "this build has no browser sessions (feature court-auction-browser, on Linux)"
                .to_owned(),
        ))
    }
}

#[async_trait]
impl CourtAuctionSessions for BrowserSessionPool {
    async fn send(&self, _: &SiteRequest) -> Result<(SessionTicket, SiteReply), TransportError> {
        match *self {}
    }

    async fn renew(&self, _: SessionTicket) {
        match *self {}
    }

    fn sessions(&self) -> Vec<SessionRecord> {
        match *self {}
    }
}
