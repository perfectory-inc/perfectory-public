//! When a server is asked to stop, so it finishes the requests in flight first.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

static LEAVING: AtomicBool = AtomicBool::new(false);

/// How long another of our services may still ask a copy that was asked to stop: it holds the address its name gave for
/// the record's 10 seconds (`dns_records` of the internal names), and the record goes as the copy is asked. With the 10
/// seconds a request may take, this is within the 30 between ECS's SIGTERM and its SIGKILL.
const STILL_ASKED: Duration = Duration::from_secs(15);

/// Resolves when no one asks this copy any more, so it may take no new request: [`STILL_ASKED`] after [`stopped`].
pub async fn unasked() {
    stopped().await;
    LEAVING.store(true, Ordering::Relaxed);
    tokio::time::sleep(STILL_ASKED).await;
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
