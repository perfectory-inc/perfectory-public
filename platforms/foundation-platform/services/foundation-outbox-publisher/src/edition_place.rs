//! Where a lane leaves its kind of the data API's files (`config/search-index.contract.json` `serving_files`): by the
//! edition of the parcels it builds, which is the one of the place registry it read.
//!
//! The registry that is the edition's in service, and its files are replaced in place, as every day; another, and they go to
//! places of their own, which the data API takes when the edition file names them. The files of the edition in service
//! that hold a parcel's number then stand as they are until the switch: the tables they were made of have moved on.

use foundation_outbox::object_storage::{ServingFile, ServingFileKind};
use foundation_publisher_core::serving_edition::{self, ServingEdition};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

use crate::search_name_index_sync::serving_store;

/// The places of one kind of file.
#[derive(Debug)]
pub struct EditionPlace {
    kind: ServingFileKind,
    /// This run's.
    pub own: ServingFileKind,
    /// The one in service's, when this run builds another edition.
    pub in_service: Option<ServingFileKind>,
    /// Whether the run builds an edition: none was named before the first one.
    of_edition: bool,
}

impl EditionPlace {
    /// Of `kind`, for a run that read the place registry at `registry`.
    ///
    /// # Errors
    /// The edition file does not answer, or names a record that is not of the kind.
    pub async fn of(kind: ServingFileKind, registry: i64) -> anyhow::Result<Self> {
        Self::by(serving_edition::read().await?.as_ref(), kind, registry)
    }

    /// Of `kind` where it always was: a run of some 시도 alone builds no edition.
    pub fn always(kind: ServingFileKind) -> Self {
        Self {
            own: kind.clone(),
            kind,
            in_service: None,
            of_edition: false,
        }
    }

    fn by(
        file: Option<&ServingEdition>,
        kind: ServingFileKind,
        registry: i64,
    ) -> anyhow::Result<Self> {
        let Some(file) = file else {
            return Ok(Self::always(kind));
        };
        let mut own = kind.of_registry(registry);
        for (edition, at) in file.editions().zip(named(file, &kind)?) {
            if edition.registry()? == registry {
                own = at;
            }
        }
        let in_service = file.in_service.place(&kind)?;
        Ok(Self {
            in_service: (in_service.name != own.name).then_some(in_service),
            own,
            kind,
            of_edition: true,
        })
    }

    /// The record this run's counts are held beside: `own`, the last one at its own place, or for the first file of an
    /// edition the one in service's.
    ///
    /// # Errors
    /// The work store refuses.
    pub async fn before<T: DeserializeOwned + Serialize + Send + Sync>(
        &self,
        own: Option<ServingFile<T>>,
    ) -> anyhow::Result<Option<ServingFile<T>>> {
        match (own, &self.in_service) {
            (None, Some(kind)) => Ok(serving_store(&[], kind.clone()).await?.record().await?),
            (own, _) => Ok(own),
        }
    }

    /// This run's place and those of every edition the file names now: what is in none of them nobody reads.
    ///
    /// The file is asked again, for a run is longer than a switch. The gateway's answer may be its hold old, so the switch
    /// names an edition for longer than that before it looks for its files a last time and puts it in service.
    ///
    /// # Errors
    /// The edition file does not answer, or names a record that is not of the kind.
    pub async fn kept(&self) -> anyhow::Result<Vec<ServingFileKind>> {
        let mut kept = vec![self.own.clone()];
        if self.of_edition {
            if let Some(file) = serving_edition::read().await? {
                kept.extend(named(&file, &self.kind)?);
            }
        }
        Ok(kept)
    }

    /// Deletes the kind's files of every edition nobody reads.
    ///
    /// # Errors
    /// The edition file does not answer, or the work store refuses.
    pub async fn clear(&self) -> anyhow::Result<()> {
        if !self.of_edition {
            return Ok(());
        }
        let kept: Vec<String> = self
            .kept()
            .await?
            .iter()
            .map(|kept| kept.edition_of(&self.kind).to_owned())
            .collect();
        let store = serving_store::<Value>(&[], self.own.clone()).await?;
        let deleted = store.keep_editions(&self.kind, &kept).await?;
        if deleted > 0 {
            tracing::info!(kind = %self.kind.name, deleted, "the files of editions nobody reads are deleted");
        }
        Ok(())
    }
}

/// Where each edition `file` names has the files of `kind`.
fn named(file: &ServingEdition, kind: &ServingFileKind) -> anyhow::Result<Vec<ServingFileKind>> {
    file.editions().map(|edition| edition.place(kind)).collect()
}

#[cfg(test)]
mod tests {
    use foundation_outbox::object_storage::PARCEL_COPY;

    use super::*;

    /// Where a run that read the registry at `registry` leaves the parcels' copy, and where the one in service is.
    fn places(file: Option<&str>, registry: i64) -> anyhow::Result<(String, Option<String>)> {
        let file = file
            .map(|file| ServingEdition::parse(file.as_bytes()))
            .transpose()?;
        let place = EditionPlace::by(file.as_ref(), PARCEL_COPY, registry)?;
        let in_service = place.in_service.map(|kind| kind.name.into_owned());
        Ok((place.own.name.into_owned(), in_service))
    }

    #[test]
    fn a_run_writes_the_edition_of_the_registry_it_read() -> anyhow::Result<()> {
        let own = |own: &str| (own.to_owned(), None);
        let beside = |own: &str, in_service: &str| (own.to_owned(), Some(in_service.to_owned()));
        assert_eq!(places(None, 31)?, own("parcels"));

        // The first edition's files are where they always were.
        let first = r#"{"schema_version": 1, "edition": "209911-30", "files": {},
            "switched_at_utc": "2099-11-01T00:00:00Z", "next": null, "previous": null}"#;
        assert_eq!(places(Some(first), 30)?, own("parcels"));
        assert_eq!(places(Some(first), 31)?, beside("parcels-31", "parcels"));

        let second = r#"{"schema_version": 1, "edition": "209912-31",
            "files": {"data-api/parcels": "copies/all/parcels-31.json"},
            "switched_at_utc": "2099-12-01T00:00:00Z", "next": null,
            "previous": {"edition": "209911-30", "files": {}}}"#;
        assert_eq!(places(Some(second), 31)?, own("parcels-31"));
        assert_eq!(
            places(Some(second), 32)?,
            beside("parcels-32", "parcels-31")
        );

        // Gone back to the first: a run of the newer registry goes on in the newer edition's place.
        let back = r#"{"schema_version": 1, "edition": "209911-30", "files": {},
            "switched_at_utc": "2099-12-02T00:00:00Z", "next": null,
            "previous": {"edition": "209912-31", "files": {"data-api/parcels": "copies/all/parcels-31.json"}}}"#;
        assert_eq!(places(Some(back), 31)?, beside("parcels-31", "parcels"));
        let file = ServingEdition::parse(back.as_bytes())?;
        let kept: Vec<_> = named(&file, &PARCEL_COPY)?
            .into_iter()
            .map(|kind| kind.name.into_owned())
            .collect();
        assert_eq!(kept, ["parcels", "parcels-31"]);
        Ok(())
    }
}
