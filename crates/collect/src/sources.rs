//! The sources: each one's `source.yaml`, and the code only it needs.

use anyhow::bail;
use chrono::{DateTime, Utc};

use crate::{
    mode::{posts::Board, releases::Catalogue, windows::Feed},
    seen::{Seen, Told},
    source::Source,
    sources::code_go_kr::Regions,
    spec::{Answers, Dataset, Spec},
};

pub mod building_hub;
pub mod code_go_kr;
pub mod court_auction;
pub mod data_go_kr_file_data;
pub mod factoryon;
pub mod ilis;
pub mod juso;
pub mod juso_public_file;
pub mod kicox;
pub mod lh;
pub mod onbid;
pub mod real_transaction;
pub mod vworld_dataset;

type MakeAnswers = fn(
    &Spec,
    &Dataset,
    &Seen,
    Option<&Seen>,
    DateTime<Utc>,
) -> anyhow::Result<Vec<Box<dyn Source>>>;

/// What makes the board of a dataset of posts, as of now.
pub type MakeBoard = fn(&Dataset, DateTime<Utc>) -> anyhow::Result<Box<dyn Board>>;

/// What makes a source's side of the engine.
#[derive(Clone, Copy)]
pub enum Make {
    /// The [`Source`]s of a dataset of answers, given what it and the list it is asked of told, as of now; and how the
    /// landed objects of one are read back.
    Answers(MakeAnswers, fn(&Answers) -> anyhow::Result<Told>),
    /// The board of a dataset of posts.
    Board(MakeBoard),
    /// The [`Source`]s of a dataset, in the order they run.
    Sources(fn(&Dataset) -> anyhow::Result<Vec<Box<dyn Source>>>),
    /// The [`Source`]s of a dataset that is asked region by region.
    Regions(fn(&Spec, &Dataset, &Regions) -> anyhow::Result<Vec<Box<dyn Source>>>),
    /// The [`Source`]s of a dataset, given the codes it is asked by when it is asked one by one; and the board of one of
    /// posts.
    Codes(
        fn(&Dataset, Vec<String>) -> anyhow::Result<Vec<Box<dyn Source>>>,
        MakeBoard,
    ),
    /// What gives the source's files by the day.
    Feed(fn(&Spec) -> anyhow::Result<Box<dyn Feed>>),
    /// A site asked as its own screens ask it: what one of its lists shows says what is asked of the others.
    Site,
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
            _ => bail!("{} lists no releases", spec.provider),
        }
    }

    /// The board of `dataset`, as of `at`.
    ///
    /// # Errors
    /// The source has none.
    pub fn board(self, dataset: &Dataset, at: DateTime<Utc>) -> anyhow::Result<Box<dyn Board>> {
        match self {
            Self::Board(make) | Self::Codes(_, make) => make(dataset, at),
            _ => bail!("{} is no board", dataset.slug),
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
        "courtauction-go-kr" => (court_auction::SOURCE, Make::Site),
        "data-go-kr-file-data" => (
            data_go_kr_file_data::SOURCE,
            Make::Sources(data_go_kr_file_data::of_dataset),
        ),
        "data-go-kr-onbid" => (onbid::SOURCE, Make::Answers(onbid::of_dataset, onbid::told)),
        "factoryon" => (factoryon::SOURCE, Make::Board(factoryon::board)),
        "ilis" => (ilis::SOURCE, Make::Codes(ilis::of_dataset, ilis::board)),
        "juso-electronic-map-bulk" => (juso::SOURCE, Make::Feed(juso::feed)),
        "juso-public-file" => (
            juso_public_file::SOURCE,
            Make::Sources(juso_public_file::of_dataset),
        ),
        "kicox" => (kicox::SOURCE, Make::Board(kicox::board)),
        "lh" => (lh::SOURCE, Make::Board(lh::board)),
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
