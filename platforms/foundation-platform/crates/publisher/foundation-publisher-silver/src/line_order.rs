//! What a lane makes of a file hangs on no order of its lines: a provider writes the same rows in another order, and a
//! choice between two of them that the SQL leaves open gives another answer then.

use serde_json::Value;

/// A file's made-up lines: twelve rows of `width` cells each, as `cell(row, position)` writes them.
pub fn lines(width: usize, delimiter: &str, cell: impl Fn(usize, usize) -> String) -> Vec<String> {
    let row = |row: usize| {
        let cells: Vec<String> = (0..width).map(|position| cell(row, position)).collect();
        cells.join(delimiter)
    };
    (0..12).map(row).collect()
}

/// `build`s from `lines` in three orders, and holds the answers to be one: each its rows, and what it counts.
pub fn hangs_on_none(
    lane: &str,
    lines: &[String],
    build: impl Fn(&str) -> anyhow::Result<(Vec<Value>, Value)>,
) -> anyhow::Result<()> {
    let backward: Vec<String> = lines.iter().rev().cloned().collect();
    let (front, back) = lines.split_at(lines.len() / 2);
    let swapped = [back, front].concat();
    let as_given = answer(build(&lines.join("\n"))?);
    anyhow::ensure!(!as_given.0.is_empty(), "{lane}: the lines made no row");
    for other in [backward, swapped] {
        assert_eq!(
            answer(build(&other.join("\n"))?),
            as_given,
            "{lane}: the order of its file's lines is in the answer"
        );
    }
    Ok(())
}

/// The rows without where and when each was read, in an order of their own.
fn answer((rows, counted): (Vec<Value>, Value)) -> (Vec<String>, Value) {
    let mut rows: Vec<String> = rows
        .into_iter()
        .map(|mut row| {
            if let Some(cells) = row.as_object_mut() {
                for of_the_read in [
                    "source_record_id",
                    "source_line_number",
                    "source_part_id",
                    "ingested_at_utc",
                ] {
                    cells.remove(of_the_read);
                }
            }
            row.to_string()
        })
        .collect();
    rows.sort();
    (rows, counted)
}
