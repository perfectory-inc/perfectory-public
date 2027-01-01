//! What is asked of a provider beyond one request: 법원경매정보 through a pool of browser sessions.

#![deny(missing_docs)]

/// Asking 법원경매정보 through a pool of browser sessions until it answers.
pub mod court_auction_asking;

pub use court_auction_asking::{
    ask, AskCounts, AskRules, AskTally, Asked, CourtAuctionSessions, PaceGate, PacePermit,
    SessionRecord, SessionTicket, SiteMethod, SiteReply, SiteRequest, TransportError,
};
