//! When a server is asked to stop, so it finishes the requests in flight first.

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
