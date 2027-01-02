//! What a run finds when it asks for what it reads, by a catalog that answers any table.

use anyhow::{anyhow, bail, Context as _};
use async_trait::async_trait;
use foundation_publisher_silver::{place_files_stage::NAMES_SOURCE, place_id_join::PLACES_SOURCE};
use lakehouse_domain::{LakehouseError, TableName, GOLD_PLACE_ID_BRIDGE};
use lakehouse_infrastructure::TableMetadataSource;
use serde_json::Value;

use super::*;
use crate::{
    gold_versions_support::contract,
    kind_versions_build::tests::opening::{catalog, AnyTable, Empty},
};

/// [`AnyTable`], but a rebuild of this one is not published yet.
#[derive(Debug)]
struct Rebuilding(&'static str);

#[async_trait]
impl TableMetadataSource for Rebuilding {
    async fn load_table(&self, table: TableName) -> Result<Option<Value>, LakehouseError> {
        let mut answer = AnyTable.load_table(table).await?;
        if let Some(answer) = answer.as_mut().filter(|_| table == self.0) {
            answer["metadata"]["refs"]["rebuild-1"] = json!({"snapshot-id": 7, "type": "branch"});
        }
        Ok(answer)
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        AnyTable.authorize(request).await
    }
}

#[tokio::test]
async fn a_run_waits_for_an_input_and_is_held_for_a_current_table() -> anyhow::Result<()> {
    let (places, names) = (PLACES_SOURCE.as_str(), NAMES_SOURCE.as_str());
    let current = contract(places)?.current_table();
    let current = current.context("the places keep one")?.table_name.as_str();
    // The bridge carries the mark the places are read at.
    let bridge = GOLD_PLACE_ID_BRIDGE.table_name.as_str();
    let tables = [places, names, current, bridge].join(",");
    let inputs = [places, names];

    let read = pins(&catalog(AnyTable, &tables)?, &inputs).await?;
    let read = read.map_err(|why| anyhow!("{why:?}"))?.0;
    assert_eq!(
        read,
        [places, names, current]
            .map(|table| (table.to_owned(), 7))
            .into()
    );

    let empty = |table| Empty {
        table,
        written: false,
    };
    for (source, table) in [
        (catalog(empty(names), &tables)?, names),
        (catalog(Rebuilding(places), &tables)?, places),
    ] {
        let waits = NotYet::Waits(InputNotReady(table.to_owned()).to_string());
        assert_eq!(pins(&source, &inputs).await?.err(), Some(waits));
    }

    let held = pins(&catalog(empty(current), &tables)?, &inputs).await?;
    let Err(NotYet::Held(why)) = held else {
        bail!("it is not held: {held:?}");
    };
    assert!(why.contains(current), "{why}");
    Ok(())
}
