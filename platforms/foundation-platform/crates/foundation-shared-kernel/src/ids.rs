//! Strongly typed identifiers shared by foundation-platform bounded contexts.
//!
//! These newtypes prevent accidental interchange between identifiers that share the same UUID
//! representation but belong to different domain concepts.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_newtype {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        // Written to and read from a `uuid` column (and `uuid[]`) as itself, in a crate that talks to a database.
        #[cfg_attr(feature = "sqlx", derive(sqlx::Type), sqlx(transparent))]
        pub struct $name(Uuid);

        impl $name {
            /// Wraps a UUID in the strongly typed identifier.
            #[must_use]
            pub const fn new(uuid: Uuid) -> Self {
                Self(uuid)
            }

            /// Returns the underlying UUID value.
            #[must_use]
            pub const fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

/// An id a service makes for a new thing of its own, and reads back as text. An id derived from what it names
/// ([`ComplexId`]) or given by a register ([`PlaceId`]) has neither.
macro_rules! minted_id {
    ($($name:ident, $doc:literal;)*) => {
        $(
            id_newtype!($name, $doc);

            impl $name {
                /// A new id, which sorts by when it was made.
                #[must_use]
                pub fn now_v7() -> Self {
                    Self(Uuid::now_v7())
                }
            }

            impl std::str::FromStr for $name {
                type Err = uuid::Error;

                fn from_str(text: &str) -> Result<Self, Self::Err> {
                    text.parse().map(Self)
                }
            }
        )*
    };
}

id_newtype!(
    ComplexId,
    "Industrial complex identifier: the one id a complex has everywhere.\n\n\
     Derived, never minted: [`ComplexId::for_official_complex_code`] is the same `UUIDv5` the\n\
     Bronze-to-Silver job writes as `complex_id`, so tiles, Gold and R2 profiles name a\n\
     complex by the same value."
);

/// Seed prefix of the industrial-complex id derivation.
///
/// The Silver load derives every `complex_id` through [`ComplexId::for_official_complex_code`]
/// (`industrial_complex_silver_stage`), which pins the same vectors.
pub const COMPLEX_ID_SEED_PREFIX: &str = "foundation-platform:catalog:industrial_complex:";

impl ComplexId {
    /// The id of the complex with this official code: `uuid5(NAMESPACE_URL, prefix + code)`.
    #[must_use]
    pub fn for_official_complex_code(official_complex_code: &str) -> Self {
        let seed = format!("{COMPLEX_ID_SEED_PREFIX}{official_complex_code}");
        Self(Uuid::new_v5(&Uuid::NAMESPACE_URL, seed.as_bytes()))
    }
}
id_newtype!(
    PlaceId,
    "The one identity of a parcel: what its rows are keyed, joined and addressed by.\n\n\
     A [`crate::Pnu`] is the label a place stands under today. It changes when a dong is renumbered, so it is\n\
     turned into its place once, where a source's row is read (`gold.place_number`), and joins nothing after that:\n\n\
     ```compile_fail,E0308\n\
     use foundation_shared_kernel::{PlaceId, Pnu};\n\n\
     fn document_of(_: PlaceId) {}\n\n\
     fn asked(pnu: Pnu) {\n\
         document_of(pnu);\n\
     }\n\
     ```"
);

impl PlaceId {
    /// The place `text` names, as the place registry writes it (a hyphenated, lowercase UUID); none for any other text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Uuid::try_parse(text)
            .ok()
            .map(Self)
            .filter(|place| place.to_string() == text)
    }
}
id_newtype!(ParcelId, "Catalog parcel identifier.");
id_newtype!(BuildingId, "Catalog building identifier.");
id_newtype!(SourceRecordId, "Catalog source record identifier.");
id_newtype!(SourceCatalogId, "Catalog Bronze source catalog identifier.");
id_newtype!(IngestionRunId, "Catalog Bronze ingestion run identifier.");
id_newtype!(BronzeObjectId, "Catalog Bronze object metadata identifier.");
id_newtype!(FileAssetId, "Catalog file asset identifier.");
id_newtype!(
    VectorTileRuntimeManifestId,
    "Catalog vector tile runtime manifest v2 identifier."
);
id_newtype!(
    VectorTileReleaseId,
    "Catalog immutable vector tile release identifier."
);
id_newtype!(
    VectorTileDataRevisionId,
    "Catalog logical vector tile data revision identifier."
);
id_newtype!(
    VectorTileBuildJobId,
    "Catalog static vector tile build job identifier."
);
id_newtype!(
    PrincipalId,
    "Opaque Foundation-local identifier for an authorized principal.\n\n\
     A Catalog entity identifier cannot be used where a principal is required.\n\n\
     ```compile_fail,E0308\n\
     use foundation_shared_kernel::{ComplexId, PrincipalId};\n\
     use uuid::Uuid;\n\n\
     fn requires_principal(_: PrincipalId) {}\n\n\
     let complex_id = ComplexId::new(Uuid::nil());\n\
     requires_principal(complex_id);\n\
     ```"
);
id_newtype!(StaffId, "Legacy-named Foundation audit staff identifier.");

minted_id! {
    MemberId, "A person who joined.";
    OrganizationId, "A brokerage or another business members belong to.";
    ListingId, "A listing.";
    ListingReportId, "A member's report of a listing.";
    PhotoUploadId, "A listing's photo on its way in, before it is the listing's.";
    DealRequestId, "A member's request to find or to place a property.";
    DealStepId, "One step a deal request took.";
    DealLeadId, "An office's answer to a deal request.";
    ConversationId, "A conversation.";
    MessageId, "A message of a conversation, and the visit it proposes.";
    ConversationPhotoId, "A photo sent in a conversation.";
    ConversationReportId, "A member's report of a conversation.";
    ContactId, "One version of a member's phone number and e-mail.";
    ClaimId, "A member's claim to an organization.";
    DocumentId, "A paper a member handed in.";
    DocumentReadingId, "One reading of a paper.";
    TermsDraftId, "A draft of the terms members agree to.";
    NotificationId, "A notification to a member.";
    LaneRunId, "A run of a lane. What it writes is named after it.";
    IdempotencyKey, "The key a caller gives a write, the same when it asks again.";
}

#[cfg(test)]
mod tests {
    use super::{ComplexId, MemberId, PlaceId};

    /// A column and a parameter of ids are the database's own `uuid` and `uuid[]`.
    #[cfg(feature = "sqlx")]
    #[test]
    fn an_id_is_a_uuid_to_the_database() {
        use sqlx::{postgres::PgHasArrayType, Postgres, Type};
        use uuid::Uuid;

        assert_eq!(
            <MemberId as Type<Postgres>>::type_info(),
            <Uuid as Type<Postgres>>::type_info()
        );
        assert_eq!(
            <MemberId as PgHasArrayType>::array_type_info(),
            <Uuid as PgHasArrayType>::array_type_info()
        );
    }

    #[test]
    fn a_minted_id_is_on_the_wire_what_its_uuid_is_and_is_read_back(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let member = MemberId::now_v7();
        let text = member.as_uuid().to_string();
        assert_eq!(serde_json::to_value(member)?, serde_json::json!(text));
        assert_eq!(
            serde_json::from_value::<MemberId>(serde_json::json!(text))?,
            member
        );
        assert_eq!(text.parse::<MemberId>()?, member);
        assert!("member".parse::<MemberId>().is_err());
        Ok(())
    }

    #[test]
    fn a_place_id_is_read_as_the_registry_writes_it_and_no_other_way() {
        let written = "00000000-0000-5000-8000-0000000000ab";
        assert_eq!(
            PlaceId::parse(written).map(|place| place.to_string()),
            Some(written.to_owned())
        );
        for other in [
            "00000000-0000-5000-8000-0000000000AB",
            "000000000000500080000000000000ab",
            "9999900101100010000",
            "",
        ] {
            assert_eq!(PlaceId::parse(other), None, "{other}");
        }
    }

    /// The ids served since the first load: another value here renames every complex.
    #[test]
    fn complex_id_is_the_lakehouse_derivation_of_the_official_code() {
        for (code, expected) in [
            ("000000", "b796bcb0-f180-5220-8007-4cf27bf4c87b"),
            ("000001", "20c71d10-9b9a-5e7a-95fc-0ffa834b3867"),
            ("111010", "7df3859c-768f-51fa-a78d-6398acd5f052"),
        ] {
            assert_eq!(
                ComplexId::for_official_complex_code(code).to_string(),
                expected,
                "{code}"
            );
        }
    }
}
