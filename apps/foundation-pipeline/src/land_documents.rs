//! What the documents of the lands say, section by section: the one table the writer is given by every lane that writes
//! them. A section it does not name leaves the documents.

use std::collections::BTreeMap;

use foundation_publisher_silver::{dataset_folders, dataset_stage::DocumentFile};
use foundation_serving_files::{
    datasets::{PARCEL, PARCEL_DAILY, UNIT, UNIT_PRICE},
    shape::{Section, PLACE},
};

/// The official source of where a land is.
pub const MAP: &str = "연속지적도";

/// What the files `file` is of are called.
pub const fn dataset(file: DocumentFile) -> &'static str {
    match file {
        DocumentFile::Slow => PARCEL,
        DocumentFile::Daily => PARCEL_DAILY,
        DocumentFile::Unit => UNIT,
        DocumentFile::UnitPrice => UNIT_PRICE,
    }
}

/// The sections that go to `file`: those of the dataset folders and, of what seldom changes, where the land is.
///
/// # Errors
/// A folder of the documents' is none of a section.
pub fn sections(file: DocumentFile) -> anyhow::Result<BTreeMap<String, Section>> {
    let mut sections = BTreeMap::new();
    if file == DocumentFile::Slow {
        let map = Section {
            sources: vec![MAP.to_owned()],
            every_parcel: true,
            ..Section::default()
        };
        sections.insert(PLACE.to_owned(), map);
    }
    for (name, stage) in dataset_folders::sections(PARCEL)? {
        let section = stage.section();
        if section.file == file {
            let section = Section {
                sources: section.sources.keys().cloned().collect(),
                other_sources: section.other_sources.keys().cloned().collect(),
                every_parcel: section.every_parcel,
            };
            sections.insert(name.to_owned(), section);
        }
    }
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each section goes to one file, and every file has one.
    #[test]
    fn what_a_day_changes_lies_apart_from_where_a_land_is() -> anyhow::Result<()> {
        let [slow, daily, units, prices] = DocumentFile::ALL.map(sections);
        let (slow, daily) = (slow?, daily?);
        assert!(units?.keys().eq(["units"]) && prices?.keys().eq(["unit_prices"]));
        assert_eq!(slow[PLACE].sources, [MAP]);
        assert!(slow["land_register"].every_parcel && !slow["factories"].every_parcel);
        assert!(!slow["land_register"].other_sources.is_empty());
        assert!(daily.contains_key("deals"));
        assert!(!daily.contains_key(PLACE));
        assert!(slow.keys().all(|name| !daily.contains_key(name)));
        Ok(())
    }
}
