// Fixture for tools/semgrep/rules/acceptance-gate-numbers-come-from-the-list.yml (`opengrep scan --test`). Not compiled.

// ruleid: acceptance-gate-numbers-come-from-the-list
const MAX_REJECTED_SHARE: f64 = 0.02;

fn refused(share: f64) -> bool {
    // ruleid: acceptance-gate-numbers-come-from-the-list
    share > 0.25
}

fn judged(share: f64) -> anyhow::Result<bool> {
    // ok: acceptance-gate-numbers-come-from-the-list
    Ok(threshold("gold_row_loss", "gold.parcel_profile")?.admits(share))
}

// ok: acceptance-gate-numbers-come-from-the-list
const RECORD_BOUND: u32 = 50;
