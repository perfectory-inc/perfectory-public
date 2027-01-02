//! Building metadata assigned to parcels.

use chrono::{DateTime, Utc};
use foundation_shared_kernel::ids::{BuildingId, ParcelId};
use serde::{Deserialize, Serialize};

/// Building entity imported from official building sources.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Building {
    /// Stable foundation-platform building identifier.
    pub id: BuildingId,
    /// Parcel that owns this building.
    pub parcel_id: ParcelId,
    /// Natural key: the title-register record this building was loaded from (관리대장 PK).
    /// What a reload upserts on, and the name a person calls the building by.
    pub register_pk: String,
    /// Source purpose code. `None` when the register stated nothing: a NULL is an answer, on the
    /// read side too since migration 20260903000003.
    pub purpose_code: Option<String>,
    /// Source structure code. `None` when the register stated nothing.
    pub structure_code: Option<String>,
    /// Official floor area (연면적) in square meters. `None` when the register wrote 0 or
    /// nothing — a zero-area building would otherwise look measured.
    pub floor_area_m2: Option<f64>,
    /// Number of above-ground stories. `None` when the register stated nothing.
    pub stories: Option<i16>,
    /// Number of below-ground (basement) floors, aggregated from the cleaned
    /// building-register floor Silver promotion. `0` when none or unknown.
    pub below_ground_floors: i16,
    /// Whether the building has a rooftop (옥탑) structure counted as a floor,
    /// derived from the cleaned building-register floor classification.
    pub has_rooftop: bool,
    /// 옥탑 공용부 allocated area (㎡) reconciled from 전유공용면적, when the
    /// building has a rooftop. `None` when there is no rooftop or it is unknown.
    pub rooftop_area_m2: Option<f64>,
    /// 옥탑 용도 (주용도 · 기타용도) reconciled from 전유공용면적. Empty when the
    /// building has no rooftop.
    pub rooftop_usage: String,
    /// Construction-approval year from the official source. `None` when the register states no
    /// plausible date — measured 15.4% of the national snapshot, never fabricated.
    pub built_year: Option<i32>,
    /// UTC timestamp when the building record was last updated.
    pub updated_at: DateTime<Utc>,
}

/// Derives the canonical `catalog.building_unit.id` from the register PK it was loaded from.
///
/// SHA-256 over a versioned namespace (part of the contract: another one is another id for every row)
/// and the natural key, taken to sixteen bytes as an RFC 9562 `UUIDv8`. A reload of the same register
/// row therefore yields the same id, which is what lets the projection loader upsert on
/// `register_pk` without ever minting a second identity for an unchanged unit.
#[must_use]
pub fn building_unit_id_for_register_pk(register_pk: &str) -> uuid::Uuid {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"perfectory.catalog.building_unit.v1\0");
    hasher.update(register_pk.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes)
}

#[cfg(test)]
mod building_unit_id_tests {
    use super::building_unit_id_for_register_pk;

    #[test]
    fn the_same_register_pk_always_yields_the_same_id() {
        let a = building_unit_id_for_register_pk("11110-100001");
        let b = building_unit_id_for_register_pk("11110-100001");

        assert_eq!(a, b, "a reload must not mint a second identity");
    }

    #[test]
    fn different_register_pks_yield_different_ids() {
        let a = building_unit_id_for_register_pk("11110-100001");
        let b = building_unit_id_for_register_pk("11110-100002");

        assert_ne!(a, b);
    }

    #[test]
    fn the_id_is_a_version_8_uuid_with_the_standard_variant() {
        let id = building_unit_id_for_register_pk("11110-100001");

        assert_eq!(id.get_version_num(), 8);
        assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
    }
}

/// Derives the canonical `catalog.building.id` from the register PK it was loaded from.
///
/// Same construction, own namespace: a building and a unit that happen to share a register PK
/// value must still never share an id. Proven distinct in the tests below.
#[must_use]
pub fn building_id_for_register_pk(register_pk: &str) -> uuid::Uuid {
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hasher.update(b"perfectory.catalog.building.v1\0");
    hasher.update(register_pk.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Uuid::from_bytes(bytes)
}

#[cfg(test)]
mod building_id_tests {
    use super::{building_id_for_register_pk, building_unit_id_for_register_pk};

    #[test]
    fn the_same_register_pk_always_yields_the_same_id() {
        assert_eq!(
            building_id_for_register_pk("1002121184"),
            building_id_for_register_pk("1002121184"),
        );
    }

    #[test]
    fn a_building_and_a_unit_with_the_same_register_pk_get_different_ids() {
        // The two tables are keyed by the same provider PK space. One namespace for both would
        // let a title row and an exclusive-part row collapse into one identity.
        assert_ne!(
            building_id_for_register_pk("1002121184"),
            building_unit_id_for_register_pk("1002121184"),
        );
    }

    #[test]
    fn the_id_is_a_version_8_uuid_with_the_standard_variant() {
        let id = building_id_for_register_pk("1002121184");

        assert_eq!(id.get_version_num(), 8);
        assert_eq!(id.get_variant(), uuid::Variant::RFC4122);
    }
}
