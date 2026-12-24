//! The sources: each one's `source.yaml`, and the code only it needs.

use anyhow::bail;

use crate::{
    mode::releases::Catalogue,
    source::Source,
    sources::code_go_kr::Regions,
    spec::{Dataset, Spec},
};

pub mod building_hub;
pub mod code_go_kr;
pub mod data_go_kr_file_data;
pub mod real_transaction;
pub mod vworld_dataset;

/// What makes a source's side of the engine.
#[derive(Clone, Copy)]
pub enum Make {
    /// The [`Source`]s of a dataset, in the order they run.
    Sources(fn(&Dataset) -> anyhow::Result<Vec<Box<dyn Source>>>),
    /// The [`Source`]s of a dataset that is asked region by region.
    Regions(fn(&Spec, &Dataset, &Regions) -> anyhow::Result<Vec<Box<dyn Source>>>),
    /// The lists of the source's releases.
    Catalogue(fn(&Spec) -> anyhow::Result<Box<dyn Catalogue>>),
}

impl Make {
    /// The lists of `spec`'s releases.
    ///
    /// # Errors
    /// The source lists none.
    pub fn catalogue(self, spec: &Spec) -> anyhow::Result<Box<dyn Catalogue>> {
        match self {
            Self::Catalogue(make) => make(spec),
            Self::Sources(_) | Self::Regions(_) => bail!("{} lists no releases", spec.provider),
        }
    }
}

/// The source a lane names.
///
/// # Errors
/// There is no such source, or its `source.yaml` does not read.
pub fn named(name: &str) -> anyhow::Result<(Spec, Make)> {
    let (text, make): (&str, Make) = match name {
        "building-hub" => (
            building_hub::SOURCE,
            Make::Catalogue(building_hub::of_source),
        ),
        "code-go-kr" => (code_go_kr::SOURCE, Make::Sources(code_go_kr::of_dataset)),
        "data-go-kr-file-data" => (
            data_go_kr_file_data::SOURCE,
            Make::Sources(data_go_kr_file_data::of_dataset),
        ),
        "real-transaction-open-api" => (
            real_transaction::SOURCE,
            Make::Regions(real_transaction::of_dataset),
        ),
        "vworld-dataset" => (
            vworld_dataset::SOURCE,
            Make::Catalogue(vworld_dataset::of_source),
        ),
        _ => bail!("there is no source {name:?}"),
    };
    Ok((Spec::of(text)?, make))
}
