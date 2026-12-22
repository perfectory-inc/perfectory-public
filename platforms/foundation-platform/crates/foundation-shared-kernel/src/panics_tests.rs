//! Each panic runs in this binary started again: it must end that process, not only its own test.

use std::{process::Command, time::Duration};

const PANICS: &str = "PANICS_HERE";

/// Runs the test `name` of this binary again, in a process of its own where it panics.
fn ends_by_abort(name: &str) -> std::io::Result<bool> {
    let run = Command::new(std::env::current_exe()?)
        .args(["--exact", &format!("panics::tests::{name}")])
        .env(PANICS, "1")
        .output()?;
    // A test that only fails exits 101; an abort is a signal, which has no code (on Windows, a code of its own).
    Ok(!run.status.success() && run.status.code() != Some(101))
}

#[tokio::test]
#[allow(clippy::panic)]
async fn a_background_task_s_panic_ends_the_process() -> std::io::Result<()> {
    if std::env::var_os(PANICS).is_some() {
        super::in_background(async { panic!("in the background") });
        tokio::time::sleep(Duration::from_secs(5)).await;
        return Err(std::io::Error::other("the process outlived its panic"));
    }
    assert!(ends_by_abort("a_background_task_s_panic_ends_the_process")?);
    Ok(())
}

#[test]
#[allow(clippy::panic)]
fn a_lane_s_panic_ends_the_process() -> std::io::Result<()> {
    if std::env::var_os(PANICS).is_some() {
        super::end_the_process();
        // A thread whose end nobody asks for.
        std::thread::spawn(|| panic!("beside the run"));
        std::thread::sleep(Duration::from_secs(5));
        return Err(std::io::Error::other("the process outlived its panic"));
    }
    assert!(ends_by_abort("a_lane_s_panic_ends_the_process")?);
    Ok(())
}
