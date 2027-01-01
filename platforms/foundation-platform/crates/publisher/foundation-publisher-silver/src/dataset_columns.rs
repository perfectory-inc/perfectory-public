//! What the folder of a table says of its columns: the values each can mean.
//!
//! A value out of its column's `range` is one the source wrote wrong. The table keeps it as written, and a section's SQL
//! is given the column empty there, with the column's name in the row's [`ODD`]. So the range is written once, beside the
//! column, and no document has one of its own. Who asks whether two rows are of one thing reads the value `as_written`.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use dataset_folder::{Column, Definition, Read};

use crate::dataset_stage::contract;

/// The column in which a row names those it is given empty, their values out of range.
pub const ODD: &str = "odd";

/// How the SQL is given a column with a range.
#[derive(Debug)]
pub struct Held {
    /// Whether the value of the table's row `m` is out of range.
    pub out: String,
    /// The SQL file of the one step that is given it to show, when another table tells of it too.
    pub step: Option<String>,
}

/// The columns with a range, by table and name.
pub type Tables = BTreeMap<&'static str, BTreeMap<&'static str, Held>>;

/// The table of the folder at `place` under `datasets/`, by its `definition` (the text of `dataset.yaml`), and those of its columns with a range.
///
/// # Errors
/// Refuses a range with no end, a step of a column without one, and a column the table has not. So is its number: an input that reads that is given the
/// rows of every number the place has held.
pub fn held_by(
    place: &str,
    definition: &str,
) -> anyhow::Result<(&'static str, BTreeMap<&'static str, Held>)> {
    let definition = Definition::read(definition)?;
    let table = definition.table_at(place);
    let contract = contract(&table)?;
    let mut held = BTreeMap::new();
    for (name, Column { range, step, .. }) in definition.columns {
        let Some([least, most]) = range else {
            ensure!(
                step.is_none(),
                "{table}.{name}: a step is of a column with a range"
            );
            continue;
        };
        let mut own = contract.columns.iter().filter(|own| own.name != "pnu");
        let own = own
            .find(|own| own.name == name)
            .with_context(|| format!("{table} has no column {name}"))?;
        // The source wrote the number as text, which the folder that reads it has a function for.
        let number = if own.logical_type == "string" {
            format!("number_of(m.{name})")
        } else {
            format!("m.{name}")
        };
        let ends = [
            least.map(|least| format!("{number} < {least}")),
            most.map(|most| format!("{number} > {most}")),
        ];
        let out = ends.into_iter().flatten().collect::<Vec<_>>().join(" OR ");
        ensure!(!out.is_empty(), "{table}.{name}: its range has no end");
        held.insert(own.name, Held { out, step });
    }
    Ok((contract.table_name.as_str(), held))
}

/// The columns `read` shows that have a range.
pub fn held_of<'a>(read: &Read, tables: &'a Tables) -> BTreeMap<&'static str, &'a Held> {
    let table = read.table.as_deref().unwrap_or_default();
    let held = tables.get(table).into_iter().flatten();
    held.filter(|(column, _)| read.columns.iter().any(|shown| shown == *column))
        .map(|(column, held)| (*column, held))
        .collect()
}
