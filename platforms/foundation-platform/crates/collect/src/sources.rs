//! The sources: each one's `source.yaml`, and the code only it needs.

use anyhow::bail;

use crate::{
    source::Source,
    spec::{Dataset, Spec},
};

pub mod data_go_kr_file_data;

/// What makes the [`Source`]s of a dataset, in the order they run.
pub type Make = fn(&Dataset) -> Vec<Box<dyn Source>>;

/// The source a lane names.
///
/// # Errors
/// There is no such source, or its `source.yaml` does not read.
pub fn named(name: &str) -> anyhow::Result<(Spec, Make)> {
    let (text, make): (&str, Make) = match name {
        "data-go-kr-file-data" => (
            data_go_kr_file_data::SOURCE,
            data_go_kr_file_data::of_dataset,
        ),
        _ => bail!("there is no source {name:?}"),
    };
    Ok((Spec::of(text)?, make))
}
