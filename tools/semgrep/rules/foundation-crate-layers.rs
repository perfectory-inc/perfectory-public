// Fixture for foundation-crate-layers.yml. Not compiled.
fn ledger() {
    // ruleid: normalization-tables-have-one-owner
    let read = "SELECT * FROM catalog.normalization_application";
    // ruleid: normalization-tables-have-one-owner
    let write = "INSERT INTO catalog.normalization_proposal_review (id) VALUES ($1)";
    // ok: normalization-tables-have-one-owner
    let other = "SELECT * FROM catalog.normalization_rule_set";
}
