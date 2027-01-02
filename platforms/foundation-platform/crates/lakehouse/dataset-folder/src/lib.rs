//! What the dataset folders say: `datasets/<group>/<name>/dataset.yaml`, read here and nowhere else.
//!
//! The publisher builds its datasets from [`Definition`]. What runs without Rust (the Dagster location, the grants, the
//! definitions, the stacks) reads [`document`], the same words as JSON with what follows from them filled in, and the
//! lakehouse contracts hold [`rust`], the tables the folders make. The program of this crate writes both
//! (`scripts/ci/verify_change.py`), and both are committed, so a folder changed without them is refused.

mod built;
mod computed;
mod definition;
mod folder;
mod loaded;
mod table;

pub use built::Built;
pub use computed::Computed;
pub use definition::{
    Absent, Column, Covers, Definition, Distribution, DocumentFile, Edition, EditionRead,
    FileCovers, Kind, Latest, Loads, LookupDefinition, Place, Read, Run, Split, Stamps,
    StepDefinition, TableOfRun, Versions, NAMES_A_PERSON, PERSON_NAME_WORDS,
};
pub use folder::{born_empty, document, folders, rust, Folder};
pub use loaded::Loaded;
pub use table::Table;
