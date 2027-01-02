//! When a server is asked to stop, so it finishes the requests in flight first.

use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use serde::Deserialize;

const NAMES: &str = include_str!("../../../config/internal-names.contract.json");

/// How long a private name is held by who asked for it, and what is added to that.
#[derive(Deserialize)]
struct Names {
    held_seconds: u64,
    spare_seconds: u64,
}

static LEAVING: AtomicBool = AtomicBool::new(false);

/// How long another of our services may still ask a copy that was asked to stop, by the address its name gave.
fn still_asked() -> serde_json::Result<Duration> {
    let names: Names = serde_json::from_str(NAMES)?;
    Ok(Duration::from_secs(
        names.held_seconds + names.spare_seconds,
    ))
}

/// Resolves when no one asks this copy any more, so it may take no new request: a while after [`stopped`].
///
/// # Errors
/// The contract of the private names is not its shape.
pub fn unasked() -> serde_json::Result<impl Future<Output = ()>> {
    let still_asked = still_asked()?;
    Ok(async move {
        stopped().await;
        LEAVING.store(true, Ordering::Relaxed);
        tokio::time::sleep(still_asked).await;
    })
}

/// Whether [`unasked`] saw this copy asked to stop. Each answer then ends its connection: a caller who kept it for the next
/// request would send that one as the server closes, and get no answer.
#[must_use]
pub fn leaving() -> bool {
    LEAVING.load(Ordering::Relaxed)
}

/// Resolves when the task is asked to stop: ECS sends SIGTERM, a terminal Ctrl-C.
pub async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod names {
    use std::time::Duration;

    /// Between ECS's SIGTERM and its SIGKILL, 30 seconds later, the last request has the 10 it may take.
    #[test]
    fn who_is_still_asked_ends_its_last_request_before_it_is_killed() -> serde_json::Result<()> {
        assert!(super::still_asked()? + Duration::from_secs(10) < Duration::from_secs(30));
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Duration;

    use tokio::time::timeout;

    /// What ECS sends a task it stops ends the wait, which nothing else has.
    #[tokio::test]
    async fn a_sigterm_is_a_stop() -> std::io::Result<()> {
        let stopped = super::stopped();
        tokio::pin!(stopped);
        // The first look installs the handler, so the signal below cannot end the test itself.
        assert!(timeout(Duration::from_millis(50), &mut stopped)
            .await
            .is_err());
        let own = std::process::id().to_string();
        assert!(std::process::Command::new("kill")
            .args(["-TERM", &own])
            .status()?
            .success());
        assert!(timeout(Duration::from_secs(5), stopped).await.is_ok());
        Ok(())
    }
}
