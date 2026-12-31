//! Where a staff member works from, for the audit events their request writes (안전성 확보조치 기준 제8조: 접속지).
//!
//! The staff console holds the staff tokens and sends the address Cloudflare gave it for the browser. The API edge adds
//! the address it was itself asked from, the console's own, so a staff member who asks with a token of their own and
//! names an address they are not at is seen by the second. A service keeps both for the request and adds them to that
//! request's staff events alone: a member who sends the header writes nothing with it.
//!
//! Every staff event passes here, so here is known too whether a request wrote one.

use std::future::Future;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

/// The header the addresses come in, the browser's first and the edge's last (`192.0.2.7, 198.51.100.9`).
pub const HEADER: &str = "x-staff-address";

tokio::task_local! {
    static SENT: Option<String>;
    static WROTE: Arc<AtomicBool>;
}

/// Runs one request's `work` with the addresses its [`HEADER`] `sent`.
pub async fn within<F: Future>(sent: Option<&str>, work: F) -> F::Output {
    WROTE
        .scope(Arc::default(), SENT.scope(sent.map(str::to_owned), work))
        .await
}

/// `work` as this request's own, for a task that outlives it.
pub fn carried<F: Future>(work: F) -> impl Future<Output = F::Output> {
    let sent = SENT.try_with(Clone::clone).ok().flatten();
    let wrote = WROTE.try_with(Arc::clone).unwrap_or_default();
    WROTE.scope(wrote, SENT.scope(sent, work))
}

/// Whether this request wrote a staff event.
#[must_use]
pub fn wrote() -> bool {
    WROTE
        .try_with(|wrote| wrote.load(Ordering::Relaxed))
        .unwrap_or_default()
}

/// A staff event's `after` with the `address` it was done from (null when none came, so its absence shows) and, when the
/// edge passed on one it was told, the address it was `through`.
#[must_use]
pub fn noted(after: &Value) -> Value {
    // Outside a request there is nothing to tell.
    let _ = WROTE.try_with(|wrote| wrote.store(true, Ordering::Relaxed));
    let sent = SENT.try_with(Clone::clone).ok().flatten();
    let hops: Vec<Option<IpAddr>> = sent
        .iter()
        .flat_map(|sent| sent.split(','))
        .map(|hop| hop.trim().parse().ok())
        .collect();
    let mut after = after.clone();
    after["address"] = json!(hops.first().copied().flatten());
    if let [_, .., edge] = hops[..] {
        after["through"] = json!(edge);
    }
    after
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_event_carries_the_addresses_its_own_request_came_from() {
        let from = |sent: &'static str| within(Some(sent), async { noted(&json!({ "seen": 1 })) });
        let (console, direct, forged) = tokio::join!(
            from("192.0.2.7, 198.51.100.9"),
            from("2001:db8::1"),
            from("nowhere, 192.0.2.7, 203.0.113.5")
        );
        let console_event = json!({ "seen": 1, "address": "192.0.2.7", "through": "198.51.100.9" });
        assert_eq!(console, console_event);
        assert_eq!(direct, json!({ "seen": 1, "address": "2001:db8::1" }));
        let forged_event = json!({ "seen": 1, "address": null, "through": "203.0.113.5" });
        assert_eq!(forged, forged_event);
        assert_eq!(noted(&json!({})), json!({ "address": null }));

        let told = within(None, async {
            let before = wrote();
            let _ = noted(&json!({}));
            (before, wrote())
        });
        assert_eq!((told.await, wrote()), ((false, true), false));

        let outlived = within(Some("192.0.2.7"), async {
            let task = tokio::spawn(carried(async { noted(&json!({})) }));
            (task.await.ok(), wrote())
        });
        assert_eq!(
            outlived.await,
            (Some(json!({ "address": "192.0.2.7" })), true)
        );
    }
}
