//! How much room a writer still has on a filesystem.
//!
//! The tile bake and the collection spool both refuse to start a write that cannot fit.

use std::path::Path;

#[cfg(not(unix))]
use anyhow::bail;
#[cfg(unix)]
use anyhow::Context;

/// The bytes an unprivileged writer may still use on the filesystem holding `path`.
///
/// # Errors
/// The filesystem does not say.
#[cfg(unix)]
pub fn free_bytes(path: &Path) -> anyhow::Result<u64> {
    let stat =
        rustix::fs::statvfs(path).with_context(|| format!("free space of {}", path.display()))?;
    Ok(stat.f_bavail.saturating_mul(stat.f_frsize))
}

/// The bytes an unprivileged writer may still use, which this host has no way to ask.
///
/// # Errors
/// Always: the writers run on Linux.
#[cfg(not(unix))]
pub fn free_bytes(path: &Path) -> anyhow::Result<u64> {
    bail!(
        "free space of {} can only be measured on the Linux bake host",
        path.display()
    )
}
