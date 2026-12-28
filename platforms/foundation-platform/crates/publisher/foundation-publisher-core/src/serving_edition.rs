//! The edition of the parcels in service (`serving_edition` of the R2 connection contract): one file names the list
//! every door reads, so a number means the same parcel at every door, and all of them change at once.
//!
//! A lane reads it to know where what it builds goes. An edition is named by the place registry it is built from, so the
//! registry's snapshot a lane read says which one that is: the edition in service is replaced in place, another gets
//! places of its own, which no door reads until the file names them.

use std::{collections::BTreeMap, sync::OnceLock, time::Duration};

use anyhow::{ensure, Context as _};
use foundation_outbox::object_storage::ServingFileKind;
use serde::{Deserialize, Serialize};

use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::r2_layout::by_pnu;

const R2_CONNECTION_CONTRACT: &str =
    include_str!("../../../../config/r2-connections.contract.json");

/// How long one read of the file may take, and how many are tried.
const READ_LIMIT: Duration = Duration::from_secs(10);
const READS: u32 = 3;

#[derive(Debug, Deserialize)]
struct R2ConnectionContract {
    serving_edition: EditionPolicy,
    parcel_by_pnu_gateway: ParcelGateway,
    vector_tile_gateway: TileGateway,
}

#[derive(Debug, Deserialize)]
struct ParcelGateway {
    public_hostname: String,
}

#[derive(Debug, Deserialize)]
struct TileGateway {
    proof_tile: String,
}

/// The contract's block.
#[derive(Debug, Deserialize)]
pub struct EditionPolicy {
    schema_version: u32,
    /// Where the file is in the lakehouse bucket.
    pub object_key: String,
    /// How long a door may answer from the file it last read.
    pub hold_seconds: u64,
    /// Where the parcel gateway gives the file.
    request_path: String,
    /// The header every answer names its edition in.
    pub header: String,
    /// The header the data API names the edition it has open beside the one in service in.
    pub next_header: String,
    files: EditionFiles,
    /// The map's unit whose tiles an edition decides.
    pub tiles_unit: String,
}

/// The names of the lists in an edition's `files`.
#[derive(Debug, Deserialize)]
struct EditionFiles {
    documents: String,
    data_api: String,
    tiles: String,
}

impl EditionPolicy {
    /// What an edition's `files` calls the manifest of `lane`'s documents.
    #[must_use]
    pub fn documents(&self, lane: ByPnuLane) -> String {
        format!("{}{}", self.files.documents, lane.name())
    }

    /// What it calls the record of the data API's files of `kind`.
    #[must_use]
    pub fn copy(&self, kind: &ServingFileKind) -> String {
        format!("{}{}", self.files.data_api, kind.name)
    }

    /// What it calls the map's list.
    #[must_use]
    pub fn tiles(&self) -> &str {
        &self.files.tiles
    }
}

/// One edition: its name and, by the names of the contract's `files`, the key of each door's list.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Edition {
    #[serde(rename = "edition")]
    pub name: String,
    pub files: BTreeMap<String, String>,
}

/// The file: the edition every door answers from, the one the data API opens before it is, and the one before.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ServingEdition {
    pub schema_version: u32,
    #[serde(flatten)]
    pub in_service: Edition,
    pub switched_at_utc: String,
    pub next: Option<Edition>,
    pub previous: Option<Edition>,
}

impl Edition {
    /// The snapshot of the place registry it is built from, the last part of its name.
    ///
    /// # Errors
    /// The name ends in no snapshot.
    pub fn registry(&self) -> anyhow::Result<i64> {
        self.name
            .rsplit_once('-')
            .and_then(|(_, snapshot)| snapshot.parse().ok())
            .with_context(|| format!("the edition {} names no registry snapshot", self.name))
    }

    /// Where it has the data API's files of `kind`: the place the kind always had when it names none.
    ///
    /// # Errors
    /// The contract does not read, or it names a record that is not of the kind.
    pub fn place(&self, kind: &ServingFileKind) -> anyhow::Result<ServingFileKind> {
        let name = policy()?.copy(kind);
        Ok(kind.at(self.files.get(&name).map(String::as_str))?)
    }

    /// The manifest `lane`'s documents are read from: the one it always had when it names none.
    ///
    /// # Errors
    /// The contract does not read, or what it names is no manifest of the lane.
    pub fn documents(&self, lane: ByPnuLane) -> anyhow::Result<String> {
        let Some(key) = self.files.get(&policy()?.documents(lane)) else {
            return Ok(by_pnu::manifest_key(lane)?.to_owned());
        };
        ensure!(
            by_pnu::is_manifest_key(lane, key),
            "the edition {} names {key:?}, no manifest of the {} lane",
            self.name,
            lane.name()
        );
        Ok(key.clone())
    }

    /// The map's list its parcels' tiles are of; `None` when it names none, and they are the last released.
    ///
    /// # Errors
    /// The contract does not read.
    pub fn tiles(&self) -> anyhow::Result<Option<&str>> {
        Ok(self.files.get(policy()?.tiles()).map(String::as_str))
    }
}

impl ServingEdition {
    /// The first file: `in_service`, and no edition before it.
    ///
    /// # Errors
    /// The contract does not read.
    pub fn first(in_service: Edition, switched_at_utc: String) -> anyhow::Result<Self> {
        Ok(Self {
            schema_version: policy()?.schema_version,
            in_service,
            switched_at_utc,
            next: None,
            previous: None,
        })
    }

    /// Where a run that read the place registry at `registry` leaves what `at` finds in an edition: in the place of the
    /// edition of that registry, else at `new`, which no door reads until an edition names it.
    ///
    /// Two editions share a place while its list had nothing to change between them. A run of the one that is not in
    /// service leaves its own at `new` too: in the shared place it would be served before its edition is.
    ///
    /// # Errors
    /// An edition names no registry, or a place that is not of its kind.
    pub fn place_of<P: PartialEq>(
        &self,
        registry: i64,
        new: P,
        at: impl Fn(&Edition) -> anyhow::Result<P>,
    ) -> anyhow::Result<P> {
        let in_service = at(&self.in_service)?;
        if self.in_service.registry()? == registry {
            return Ok(in_service);
        }
        for edition in self.next.iter().chain(&self.previous) {
            let place = at(edition)?;
            if edition.registry()? == registry && place != in_service {
                return Ok(place);
            }
        }
        Ok(new)
    }

    /// The manifest of `lane`'s documents for a run that read the place registry at `registry` ([`Self::place_of`]).
    ///
    /// # Errors
    /// As [`Self::place_of`].
    pub fn documents_of(&self, registry: i64, lane: ByPnuLane) -> anyhow::Result<String> {
        self.place_of(
            registry,
            by_pnu::edition_manifest_key(lane, registry)?,
            |edition| edition.documents(lane),
        )
    }

    /// Every edition it names: the one in service first.
    pub fn editions(&self) -> impl Iterator<Item = &Edition> {
        std::iter::once(&self.in_service)
            .chain(&self.next)
            .chain(&self.previous)
    }

    /// The file's bytes, read.
    ///
    /// # Errors
    /// They are not the contract's shape, or a name in them cannot stand in a header.
    pub fn parse(bytes: &[u8]) -> anyhow::Result<Self> {
        let file: Self = serde_json::from_slice(bytes).context("the edition file does not read")?;
        let expected = policy()?.schema_version;
        ensure!(
            file.schema_version == expected,
            "the edition file is of schema {}, not {expected}",
            file.schema_version
        );
        for Edition { name, .. } in file.editions() {
            let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
            ensure!(
                (1..=100).contains(&name.len()) && name.chars().all(plain),
                "{name:?} is no edition's name"
            );
        }
        Ok(file)
    }
}

fn contract() -> anyhow::Result<&'static R2ConnectionContract> {
    static CONTRACT: OnceLock<R2ConnectionContract> = OnceLock::new();
    if let Some(contract) = CONTRACT.get() {
        return Ok(contract);
    }
    let contract = serde_json::from_str(R2_CONNECTION_CONTRACT)
        .context("config/r2-connections.contract.json has no serving_edition")?;
    Ok(CONTRACT.get_or_init(|| contract))
}

/// What the contract says of the file and the headers.
///
/// # Errors
/// The contract does not read.
pub fn policy() -> anyhow::Result<&'static EditionPolicy> {
    Ok(&contract()?.serving_edition)
}

/// The tile everyone who judges the map's tiles reads of each unit (`z/x/y`).
///
/// # Errors
/// The contract does not read.
pub fn proof_tile() -> anyhow::Result<&'static str> {
    Ok(&contract()?.vector_tile_gateway.proof_tile)
}

/// The edition file as the parcel gateway gives it to anyone; `None` while there is none, and every list is at the place
/// it always was.
///
/// # Errors
/// The gateway did not answer, or what it gave is no edition file: never taken for none, which would put another
/// edition's files in the place of those in service.
pub async fn read() -> anyhow::Result<Option<ServingEdition>> {
    let host = &contract()?.parcel_by_pnu_gateway.public_hostname;
    let url = format!("https://{host}{}", policy()?.request_path);
    let client = reqwest::Client::builder().timeout(READ_LIMIT).build()?;
    let mut tried = 1;
    loop {
        match read_once(&client, &url).await {
            Err(error) if tried < READS => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the edition file is asked again"
                );
                tokio::time::sleep(Duration::from_secs(1)).await;
                tried += 1;
            }
            read => return read.with_context(|| format!("no edition file from {url}")),
        }
    }
}

async fn read_once(client: &reqwest::Client, url: &str) -> anyhow::Result<Option<ServingEdition>> {
    let answer = client.get(url).send().await?;
    if answer.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let bytes = answer.error_for_status()?.bytes().await?;
    ServingEdition::parse(&bytes).map(Some)
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::{FACTORY_POINTS, PARCEL_COPY};

    use super::*;

    const FILE: &str = r#"{"schema_version": 1, "edition": "209912-31",
        "files": {"data-api/parcels": "serving/data-api/all/parcels-31.json", "tiles": "tiles/31.json"},
        "switched_at_utc": "2099-12-01T00:00:00Z", "next": null,
        "previous": {"edition": "209911-30", "files": {}}}"#;

    #[test]
    fn an_edition_says_its_registry_and_where_its_files_are() -> anyhow::Result<()> {
        let file = ServingEdition::parse(FILE.as_bytes())?;
        let registries: Vec<i64> = file
            .editions()
            .map(Edition::registry)
            .collect::<Result<_, _>>()?;
        assert_eq!(registries, [31, 30]);
        assert_eq!(file.in_service.place(&PARCEL_COPY)?.name, "parcels-31");
        assert_eq!(
            file.in_service.place(&FACTORY_POINTS)?.name,
            "factory-points"
        );
        // Written as it was read: the switch puts one edition in the other's place.
        let written = serde_json::to_vec(&file)?;
        assert_eq!(ServingEdition::parse(&written)?, file);
        Ok(())
    }

    /// The parcel documents' manifest a run that read the registry at each snapshot writes.
    #[test]
    fn an_edition_not_in_service_is_never_written_over_the_one_that_is() -> anyhow::Result<()> {
        let file =
            |next: &str| ServingEdition::parse(FILE.replace(r#""next": null"#, next).as_bytes());
        let of = |file: &ServingEdition, registry| file.documents_of(registry, ByPnuLane::Parcel);
        let (always, new) = (by_pnu::manifest_key(ByPnuLane::Parcel)?, |registry| {
            by_pnu::edition_manifest_key(ByPnuLane::Parcel, registry)
        });
        // The edition in service names no manifest of the lane, and the one before it neither.
        let first = file(r#""next": null"#)?;
        assert_eq!(of(&first, 31)?, always);
        assert_eq!(of(&first, 32)?, new(32)?);
        assert_eq!(of(&first, 30)?, new(30)?);
        // The next one names its own.
        let named = r#""next": {"edition": "209912-32", "files": {
            "documents/parcel": "serving/parcels/by-pnu/editions/7/manifest.json"}}"#;
        assert_eq!(of(&file(named)?, 32)?, new(7)?);
        // What is not a manifest of the lane is refused, not written over.
        let foreign = named.replace("/editions/7/manifest", "/v1/9999900000100000000");
        assert!(of(&file(&foreign)?, 32).is_err());
        Ok(())
    }

    #[test]
    fn a_file_of_another_schema_or_name_is_refused() {
        for (from, to) in [
            (r#""schema_version": 1"#, r#""schema_version": 2"#),
            ("209912-31", "2099 12"),
            ("209911-30", ""),
        ] {
            let other = FILE.replace(from, to);
            assert!(ServingEdition::parse(other.as_bytes()).is_err(), "{to}");
        }
        let unnamed = Edition {
            name: "209912".to_owned(),
            files: BTreeMap::new(),
        };
        assert!(unnamed.registry().is_err());
    }
}
