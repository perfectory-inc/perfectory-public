//! What a run owes: each (edition, 시도) the table has no row of, from the ZIPs at the contract's
//! load granularity.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::owed;

fn object(edition: &str, region: &str) -> Value {
    json!({
        "object_key": format!("bronze/source=vworldkr__parcel/synthetic-{edition}-{region}.zip"),
        "region_code": region,
        "granularity": if region.len() == 2 { "sido" } else { "sigungu" },
    })
}

/// A 시도 the table holds rows of is not owed again, the other covering is never read, and an
/// edition the table has no row of is owed whole, oldest edition first.
#[test]
fn a_region_is_owed_when_the_table_has_no_row_of_it() -> anyhow::Result<()> {
    let contract = json!({
        "snapshot_id_prefix": "vworldkr__parcel-",
        "load_granularity": "sigungu",
        "editions": {
            "209902": {"objects": [object("209902", "99101")]},
            "209901": {"objects": [
                object("209901", "99"),
                object("209901", "99101"),
                object("209901", "99102"),
                object("209901", "98101"),
            ]},
        },
    });
    let held = BTreeMap::from([(
        "vworldkr__parcel-209901".to_owned(),
        BTreeSet::from(["99".to_owned()]),
    )]);
    let found = owed(&contract, &held)?
        .into_iter()
        .map(|region| {
            (
                region.edition,
                region.snapshot,
                region.sido,
                region.objects.len(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        found,
        [
            (
                "209901".to_owned(),
                "vworldkr__parcel-209901".to_owned(),
                "98".to_owned(),
                1
            ),
            (
                "209902".to_owned(),
                "vworldkr__parcel-209902".to_owned(),
                "99".to_owned(),
                1
            ),
        ]
    );
    Ok(())
}
