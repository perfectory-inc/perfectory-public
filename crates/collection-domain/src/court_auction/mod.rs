//! 법원경매정보 (courtauction.go.kr) collection rules that hold without I/O.
//!
//! Every value these rules use comes from the source's `source.yaml`: the types here carry no
//! defaults. The transport, the queue and Bronze stay outside.

/// What a site answer is: data, a block, or a failure.
pub mod answer;

/// The row fingerprint that says whether a list row changed.
pub mod change;

/// The adaptive number of requests in flight per endpoint group.
pub mod pace;

/// When a case's detail is due again.
pub mod recrawl;

pub use answer::{classify, Answer, BlockSignals, Blocked, Failed};
pub use change::fingerprint;
pub use pace::PaceRule;
pub use recrawl::{due, CaseView, RecrawlRule};
