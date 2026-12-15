// Fixture for tools/semgrep/rules/two-sides-are-compared-by-the-shared-fold.yml (`opengrep scan --test`). Not compiled.

fn the_spools_of_2026_12_15(a: &str, b: &str) -> String {
    format!(
        // ruleid: two-sides-are-compared-by-the-shared-fold
        "SELECT DISTINCT pnu FROM ((SELECT * FROM {a} EXCEPT ALL SELECT * FROM {b}) UNION ALL (SELECT * FROM {b} EXCEPT ALL SELECT * FROM {a}))"
    )
}

const MOVED_ANCHORS: &str = "\
WITH moved AS (SELECT DISTINCT zone_code FROM ( \
  // ruleid: two-sides-are-compared-by-the-shared-fold
  (SELECT * FROM zone_anchors EXCEPT SELECT * FROM zone_anchors_old)))";

fn the_spools_folded(a: &str, b: &str) -> String {
    // ok: two-sides-are-compared-by-the-shared-fold
    crate::row_fold::changed_keys_sql(&["pnu"], a, b)
}

// ok: two-sides-are-compared-by-the-shared-fold
// A comment may name the form it replaced: a row-wise `EXCEPT ALL` held both sides.
fn comment_only() {}
