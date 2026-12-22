//! Where a panic stops: a request's at its own answer, everything else's at the process.
//!
//! The release unwinds, so a server's `CatchPanicLayer` turns one request's panic into its 500 and the requests beside
//! it go on. A task nobody waits for, or a lane's run, must not end quietly instead: each ends the process, which ECS
//! starts again or reports as failed.

use std::{future::Future, process::abort};

use tokio::task::JoinHandle;

/// Runs `task` beside the requests for as long as the process: its panic ends the process.
pub fn in_background<T: Send + 'static>(
    task: impl Future<Output = T> + Send + 'static,
) -> JoinHandle<T> {
    tokio::spawn(async move {
        match tokio::spawn(task).await {
            Ok(done) => done,
            Err(error) if error.is_panic() => abort(),
            // The runtime is stopping, and this task with it.
            Err(_) => std::future::pending().await,
        }
    })
}

/// Makes every panic of this process end it, once it is printed: for a lane, whose run must fail where it broke.
pub fn end_the_process() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        print(panic);
        abort();
    }));
}

#[cfg(test)]
#[path = "panics_tests.rs"]
mod tests;
