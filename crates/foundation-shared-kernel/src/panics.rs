//! Where a panic stops: a request's at its own answer, everything else's at the process.
//!
//! The release unwinds, so a server's `CatchPanicLayer` turns one request's panic into its 500 and the requests beside it
//! go on. A task nobody waits for, or a lane's run, must not end quietly instead: each ends the process, which ECS starts
//! again or reports as failed.

use std::{future::Future, process::abort};

use tokio::task::JoinHandle;

/// Ends the process when a panic unwinds past it. A task that ends or is cancelled only drops it.
struct EndsWithItsPanic;

impl Drop for EndsWithItsPanic {
    fn drop(&mut self) {
        if std::thread::panicking() {
            abort();
        }
    }
}

/// Runs `task` beside the requests: its panic ends the process.
pub fn in_background<T: Send + 'static>(
    task: impl Future<Output = T> + Send + 'static,
) -> JoinHandle<T> {
    tokio::spawn(async move {
        let _ends = EndsWithItsPanic;
        task.await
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
mod tests;
