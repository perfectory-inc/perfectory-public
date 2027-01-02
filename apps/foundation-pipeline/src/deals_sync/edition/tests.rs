use std::io::Read as _;

use flate2::read::GzDecoder;
use serde_json::{json, Value};

use super::*;
use crate::{
    deals_sync::{
        mapped::tests::town,
        placed::tests::{deal, inputs_with, nameless},
        tests::{empty_inputs, source},
    },
    edition_tables::tests::{given, Coming},
    search_index_contract::index_contract,
};

/// What a run on the day `today` gives of `datasets`.
async fn edition(
    connection: &Connection,
    contract: &IndexContract,
    today: &str,
    datasets: &[&str],
) -> anyhow::Result<Coming> {
    prepare(
        connection,
        contract,
        &Source::Local,
        today.parse()?,
        &|any| any.iter().any(|dataset| datasets.contains(dataset)),
    )?;
    let mut tables = tables(contract, "", "7");
    tables.retain(|table| datasets.contains(&table.dataset));
    given(connection, tables, None).await
}

/// The deal under a code that became another lies with that one's, and one under a code that was divided stays under its
/// own.
#[tokio::test]
async fn every_standing_deal_is_once_under_the_code_in_force() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = Connection::open_in_memory()?;
    empty_inputs(&connection, &contract)?;
    source(&connection, &contract.deals_by_year)?;
    let deals = Source::Local.of(&contract.deals_by_year.source)?;
    connection.execute_batch(&format!(
        "INSERT INTO {codes} BY NAME SELECT * FROM (VALUES \
           ('9999920101', '9999910102', 'current'), ('9999930101', NULL, 'split')) AS t(code, current_code, status); \
         UPDATE {deals} SET legal_dong_code = '9999920101' WHERE row_key = 'placed'; \
         UPDATE {deals} SET legal_dong_code = '9999930101', land_area_m2 = 2, building_area_m2 = 4, \
                            building_type = '일반', land_use = '일반공업지역' WHERE row_key = 'factory';",
        codes = Source::Local.of(&contract.regions.codes)?,
    ))?;
    // One of the land is of the day after.
    let edition = edition(&connection, &contract, "2099-01-03", &[DEAL]).await?;
    let columns = ["key", "zone", "sold", "deal_amount_10k_krw"];
    assert_eq!(
        edition.rows(DEAL, &columns).await?,
        [
            "99999101l0120981231 7 whole 8",
            "99999101l0120990103 7 whole 2",
            "99999101l0120990104 7 whole 3",
            "99999101l0220990102 7 whole 1",
            "99999301f0120990108 0 whole 9",
        ],
        "no cancelled or removed one, none without a 법정동, and no other kind"
    );
    let prices = [
        "price_basis",
        "price_10k_krw_per_m2",
        "price_10k_krw_per_building_m2",
    ];
    let priced = edition.rows(DEAL, &prices).await?;
    let ends = [priced.first(), priced.last()].map(|row| row.map(String::as_str));
    assert_eq!(ends, [Some("land - -"), Some("land 4.5 2.25")]);
    let fact = edition.fact(DEAL).await?;
    let as_of = &fact.built["00"].as_of;
    assert_eq!(
        DealKind::ALL.map(|kind| as_of.get(kind.source()).map(String::as_str)),
        [Some("2099-01-03"), None, None],
        "not a day to come, and no day of a kind without a deal"
    );
    Ok(())
}

/// The parcel `a` is inside one complex, `b` inside two, and `c` inside none.
#[tokio::test]
async fn a_deal_is_with_every_complex_it_may_be_in() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = Connection::open_in_memory()?;
    let either = json!({ "place_candidate_count": 2 });
    let both = json!({
        "place_candidate_count": 1, "place_lots": ["9999910101100010000", "9999910101100030000"]
    });
    inputs_with(
        &connection,
        &contract,
        &[
            (
                "a",
                vec![
                    deal("k-1", 1, &json!({})),
                    deal("k-2", 2, &either),
                    deal("k-4", 4, &both),
                ],
            ),
            (
                "b",
                vec![deal("k-2", 2, &either), deal("k-3", 3, &json!({}))],
            ),
            ("c", vec![deal("k-4", 4, &both)]),
        ],
    )?;
    connection.execute_batch(&format!(
        "INSERT INTO {} BY NAME SELECT 'c2' AS complex_id, 4326 AS geometry_srid, 1 AS version_seq, \
           ST_AsWKB(ST_MakeEnvelope(127.123505, 36.1234, 127.1236, 36.1236)) AS geometry_wkb;",
        Source::Local.of(&contract.complexes.shapes)?
    ))?;
    let edition = edition(&connection, &contract, "2099-01-03", &[COMPLEX_DEAL]).await?;
    let columns = ["key", "code", "nth", "official", "within"];
    assert_eq!(
        edition.rows(COMPLEX_DEAL, &columns).await?,
        [
            "c1/f20990101 9999910101 1 true c1",
            "c1/f20990101 9999910101 2 false c1 c1,c2",
            "c1/f20990101 9999910101 3 false c1,c2",
            "c1/f20990101 9999910101 4 true -",
            "c2/f20990101 9999910101 2 false c1 c1,c2",
            "c2/f20990101 9999910101 3 false c1,c2",
        ],
        "a parcel outside every complex keeps its deal from being inside any"
    );
    let amounts = ["deal_amount_10k_krw", "sold", "zone"];
    let told = edition.rows(COMPLEX_DEAL, &amounts).await?;
    assert_eq!(told.last().map(String::as_str), Some("3 unknown 7"));
    Ok(())
}

/// The documents are written anew a 시도 at a time: the others are told meanwhile.
#[tokio::test]
async fn documents_that_name_no_deal_keep_only_their_own_waiting() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = Connection::open_in_memory()?;
    town(&connection, &contract)?;
    connection.execute_batch(&format!(
        "INSERT INTO {shapes} BY NAME SELECT 'c1' AS complex_id, 4326 AS geometry_srid, 1 AS version_seq, \
           ST_AsWKB(ST_MakeEnvelope(127.1234, 36.1234, 127.1236, 36.1236)) AS geometry_wkb; \
         INSERT INTO {documents} BY NAME SELECT 'a' AS place_id, '{document}' AS real_transaction_json, 1 AS version_seq;",
        shapes = Source::Local.of(&contract.complexes.shapes)?,
        documents = Source::Local.of(&contract.deals_by_year.placed.documents)?,
        document = json!({ "transactions": [nameless()], "transactions_omitted": 0 }),
    ))?;
    let prepared = prepare(
        &connection,
        &contract,
        &Source::Local,
        "2099-01-03".parse()?,
        &|_| true,
    )?;
    assert!(
        prepared.nameless && prepared.most_of_a_cell.is_some(),
        "{prepared:?}"
    );
    let mut tables = tables(&contract, "", "7");
    tables.retain(|table| [DEAL, DEAL_CELL].contains(&table.dataset));
    let edition = given(&connection, tables, None).await?;
    assert!(!edition.rows(DEAL, &["key"]).await?.is_empty());
    assert!(!edition.rows(DEAL_CELL, &["key"]).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn the_map_is_told_of_the_deals_at_their_parcels() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let connection = Connection::open_in_memory()?;
    town(&connection, &contract)?;
    connection.execute_batch(&format!(
        "INSERT INTO {} BY NAME SELECT 1 AS version_seq, 'region' AS kind, code AS name_id, name, name AS display_name, \
           code AS legal_dong_code, 36.1235 AS lat, 127.1235 AS lon \
         FROM (VALUES ('9999900000', '새시'), ('9999910100', '임시면'), ('9999910101', '임시리'), \
                      ('9999920100', '빈면')) AS t(code, name);",
        Source::Local.of(&contract.table)?
    ))?;
    let datasets = [DEAL_CELL, DEAL_REGIONS];
    let edition = edition(&connection, &contract, "2099-01-03", &datasets).await?;
    let cells = edition.rows(DEAL_CELL, &["key", "answer"]).await?;
    let [cell] = &cells[..] else {
        anyhow::bail!("one square: {cells:?}");
    };
    let (key, answer) = cell.split_once(' ').unwrap_or_default();
    assert_eq!(key, "1397706426");
    let answer: Value = serde_json::from_str(answer)?;
    assert_eq!(answer["parcels"]["place_id"], json!(["a", "b", "c"]));
    assert_eq!(answer["parcels"]["deal_count"], json!([3, 1, 2]));
    assert_eq!(
        answer["deals"]["amount_10k_krw"],
        json!([9, 2, 1, 3, 10, 4])
    );
    assert_eq!(answer["left_out_deal_count"], 0);

    let mut told = Vec::new();
    for key in ["factory-sigungu", "factory-legal_dong", "land-sigungu"] {
        let answer = edition.answer(DEAL_REGIONS, key).await?;
        let mut text = String::new();
        GzDecoder::new(&answer[..]).read_to_string(&mut text)?;
        let answer: Value = serde_json::from_str(&text)?;
        let regions = answer["regions"].as_array().into_iter().flatten();
        let regions: Vec<_> = regions
            .map(|region| {
                json!([
                    region["code"],
                    region["name"],
                    region["deal_count"],
                    region["placed_deal_count"]
                ])
            })
            .collect();
        told.push(json!([answer["from"], answer["to"], regions]));
    }
    assert_eq!(
        told,
        [
            json!(["2098-01-03", "2099-01-02", [["99999", "새시", 9, 6]]]),
            json!(["2098-01-03", "2099-01-02", [["99999101", "임시면", 9, 6]]]),
            json!([null, null, []]),
        ],
        "a region without a deal is left out, and a kind without one has no day"
    );
    Ok(())
}
