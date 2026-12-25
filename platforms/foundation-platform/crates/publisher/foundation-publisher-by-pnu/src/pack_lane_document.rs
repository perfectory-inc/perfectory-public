//! The served document of a pack-only lane: its Gold panel row, rendered by rule.
//!
//! A pack-only lane's Gold is one row per PNU with at least one `*_json` content column (checked
//! when the contract is read). The document is the lane's document schema, the PNU, the Gold
//! snapshot it was read from, then each content column in the Gold contract's column order: a
//! `*_json` column's JSON under its name without `_json`, any other column's value as it is under
//! its own name (a kind's `attached_via` path or a count):
//!
//! `{"schema_version":…,"pnu":…,"source":{"table":…,"iceberg_snapshot_id":…},"units":[…]}`
//!
//! A lane whose subject the schema registry lists writes `schema_revision` after
//! `schema_version` once its current revision is one the registry made.
//!
//! A document too large for one request is served as pages, when the lane's schema declares `page`:
//! each page is the document itself, stamped `page`, with its share of the content's lists.
//!
//! It is a pure function of the snapshot and the row, so a re-bake writes the same bytes. No code
//! is written per lane: a new kind of data is a Gold panel and a contract entry.

use std::ops::Range;

use anyhow::{ensure, Context};
use serde::Serialize;
use serde_json::{Map as JsonMap, Value as JsonValue};

use crate::by_pnu_gateway_contract::{pack_lane_content_column, section_pack_policy, PackLane};
use crate::document_pages::{self, PageOf, Paged, Served};

/// Where a document was read from: the Gold table and its snapshot.
#[derive(Serialize)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub(crate) struct Source<'a> {
    table: &'a str,
    iceberg_snapshot_id: &'a str,
}

/// The content fields of `lane`'s document: (field name, Gold column), in column order.
pub fn fields(lane: &PackLane) -> Vec<(&'static str, &'static str)> {
    lane.gold
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| pack_lane_content_column(name))
        .map(|name| (name.strip_suffix("_json").unwrap_or(name), name))
        .collect()
}

/// The key `row` answers for in `lane`: its PNU, then its key suffix when the lane has one. The
/// bake selects, groups and writes by this key.
///
/// # Errors
/// Refuses a row without a PNU, or without a suffix of the lane's pattern.
pub fn key(lane: &PackLane, row: &JsonMap<String, JsonValue>) -> anyhow::Result<String> {
    let pnu = row
        .get("pnu")
        .and_then(JsonValue::as_str)
        .filter(|pnu| is_pnu(pnu))
        .with_context(|| format!("a {} row has no PNU", lane.gold.table_name))?;
    let Some(suffix) = &lane.key_suffix else {
        return Ok(pnu.to_owned());
    };
    let value = row
        .get(suffix.column)
        .and_then(JsonValue::as_str)
        .filter(|value| suffix.admits(value))
        .with_context(|| {
            format!(
                "{pnu}: {} is not a {} key suffix",
                suffix.column, lane.gold.table_name
            )
        })?;
    Ok(format!("{pnu}{value}"))
}

/// `lane`'s document of one Gold row, and the key it answers for.
///
/// # Errors
/// Refuses a row without a PNU of the lane's grammar, and a content column that is absent or not
/// JSON text.
pub fn render(
    lane: &PackLane,
    table: &str,
    iceberg_snapshot_id: &str,
    row: &JsonMap<String, JsonValue>,
) -> anyhow::Result<(String, Vec<u8>)> {
    let key = key(lane, row)?;
    let pnu = key[..19].to_owned();
    let mut document = Vec::with_capacity(256);
    document.extend_from_slice(b"{\"schema_version\":");
    serde_json::to_writer(&mut document, &lane.document_schema_version)?;
    // A registered subject's revision rides beside its major: information only.
    if let Some(revision) = lane.document_schema_revision {
        document.extend_from_slice(format!(",\"schema_revision\":{revision}").as_bytes());
    }
    document.extend_from_slice(b",\"pnu\":");
    serde_json::to_writer(&mut document, &pnu)?;
    document.extend_from_slice(b",\"source\":");
    serde_json::to_writer(
        &mut document,
        &Source {
            table,
            iceberg_snapshot_id,
        },
    )?;
    for (field, column) in fields(lane) {
        let value = if column.ends_with("_json") {
            let text = row
                .get(column)
                .and_then(JsonValue::as_str)
                .with_context(|| format!("{pnu}: {column} is absent or not text"))?;
            serde_json::from_str(text).with_context(|| format!("{pnu}: {column} is not JSON"))?
        } else {
            match row.get(column) {
                None | Some(JsonValue::Null) => JsonValue::Null,
                Some(
                    value @ (JsonValue::String(_) | JsonValue::Number(_) | JsonValue::Bool(_)),
                ) => value.clone(),
                Some(_) => anyhow::bail!("{pnu}: {column} is not a scalar"),
            }
        };
        document.push(b',');
        serde_json::to_writer(&mut document, field)?;
        document.push(b':');
        serde_json::to_writer(&mut document, &value)?;
    }
    document.push(b'}');
    Ok((key, document))
}

/// How `lane`'s rendered document `whole` is served: whole, or as pages where the lane serves them.
///
/// # Errors
/// Returns an error when the document is not a rendered one or the contract cannot be read.
pub fn served(lane: &PackLane, whole: Vec<u8>) -> anyhow::Result<Served> {
    if !lane.document_pages {
        return Ok(Served::Whole(whole));
    }
    let inflated_max = section_pack_policy()?
        .read_path
        .request_cpu_budget
        .pages
        .inflated_max_bytes;
    let pager = Pager::of(lane, serde_json::from_slice(&whole)?);
    document_pages::served(&pager, whole, Some(inflated_max))
}

/// Where a page says which it is, and why a document is not served.
const PAGE: &str = "page";
const WITHHELD: &str = "withheld";

/// A rendered document and its lists: each content field that is a list, and each list directly in
/// a content field that is an object. A page boundary falls between their elements; everything
/// else of the document is on every page.
struct Pager {
    document: JsonValue,
    /// The document with its lists emptied.
    frame: JsonValue,
    /// The lists' JSON pointers, in content order.
    lists: Vec<String>,
}

impl Pager {
    fn of(lane: &PackLane, document: JsonValue) -> Self {
        let mut lists = Vec::new();
        for (field, _) in fields(lane) {
            match &document[field] {
                JsonValue::Array(_) => lists.push(format!("/{field}")),
                JsonValue::Object(content) => lists.extend(
                    content
                        .iter()
                        .filter(|(_, value)| value.is_array())
                        .map(|(name, _)| format!("/{field}/{name}")),
                ),
                _ => {}
            }
        }
        let mut frame = document.clone();
        for list in &lists {
            if let Some(list) = list_mut(&mut frame, list) {
                list.clear();
            }
        }
        Self {
            document,
            frame,
            lists,
        }
    }

    /// Every element of the lists, in order, with the list it is of.
    fn elements(&self) -> impl Iterator<Item = (&str, &JsonValue)> {
        self.lists.iter().flat_map(|list| {
            self.document
                .pointer(list)
                .and_then(JsonValue::as_array)
                .into_iter()
                .flatten()
                .map(move |element| (list.as_str(), element))
        })
    }
}

fn list_mut<'a>(document: &'a mut JsonValue, list: &str) -> Option<&'a mut Vec<JsonValue>> {
    document.pointer_mut(list).and_then(JsonValue::as_array_mut)
}

impl Paged for Pager {
    fn pieces(&self) -> anyhow::Result<Vec<Vec<u8>>> {
        self.elements()
            .map(|(_, element)| Ok(serde_json::to_vec(element)?))
            .collect()
    }

    fn page(&self, of: PageOf, pieces: Range<usize>) -> anyhow::Result<Vec<u8>> {
        let mut page = self.frame.clone();
        page[PAGE] = serde_json::to_value(of)?;
        for (list, element) in self.elements().skip(pieces.start).take(pieces.len()) {
            list_mut(&mut page, list)
                .context("a page keeps its document's lists")?
                .push(element.clone());
        }
        Ok(serde_json::to_vec(&page)?)
    }

    fn joins(&self, pages: &[Vec<u8>]) -> anyhow::Result<bool> {
        let mut joined = self.frame.clone();
        for page in pages {
            let mut page: JsonValue = serde_json::from_slice(page)?;
            for list in &self.lists {
                let part = list_mut(&mut page, list).context("a page keeps every list")?;
                list_mut(&mut joined, list)
                    .context("a document keeps its lists")?
                    .append(part);
            }
        }
        Ok(joined == self.document)
    }

    fn withheld(&self, reason: &str) -> anyhow::Result<Vec<u8>> {
        let mut page = self.frame.clone();
        page[PAGE] = serde_json::to_value(PageOf { index: 1, count: 1 })?;
        page[WITHHELD] = reason.into();
        Ok(serde_json::to_vec(&page)?)
    }
}

/// Checks that `bytes` is a document of `lane`: its schema, a PNU, its source and every field.
///
/// # Errors
/// Names what is missing.
pub fn check(lane: &PackLane, schema: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let document: JsonValue =
        serde_json::from_slice(bytes).context("the documents fragment is not JSON")?;
    ensure!(
        document.get("schema_version").and_then(JsonValue::as_str) == Some(schema)
            && document
                .get("pnu")
                .and_then(JsonValue::as_str)
                .is_some_and(is_pnu)
            && document.get("source").is_some_and(JsonValue::is_object)
            && fields(lane)
                .iter()
                .all(|(field, _)| document.get(*field).is_some())
            && lane.key_suffix.as_ref().is_none_or(|suffix| {
                document
                    .get(suffix.column)
                    .and_then(JsonValue::as_str)
                    .is_some_and(|value| suffix.admits(value))
            }),
        "the documents fragment is not a {schema} document"
    );
    Ok(())
}

use foundation_shared_kernel::pnu::is_pnu;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::by_pnu_gateway_contract::ByPnuLane;

    fn lane() -> anyhow::Result<&'static PackLane> {
        ByPnuLane::named("unit-price")?
            .and_then(ByPnuLane::pack_lane)
            .context("the contract names the unit-price lane")
    }

    /// A building id of the unit-price lane's key suffix.
    const BUILDING: &str = "00000000-0000-0000-0000-00000000000b";

    fn row(units: &str) -> JsonMap<String, JsonValue> {
        let mut row = JsonMap::new();
        row.insert("pnu".to_owned(), "9999900000100000000".into());
        row.insert("building_id".to_owned(), BUILDING.into());
        row.insert("units_json".to_owned(), units.into());
        row.insert("row_digest".to_owned(), "a".repeat(64).into());
        row.insert("source_snapshot_id".to_owned(), "synthetic".into());
        row.insert("published_at_utc".to_owned(), "2099-01-01T00:00:00Z".into());
        row
    }

    #[test]
    fn a_row_renders_its_content_columns_by_rule_and_the_same_bytes_twice() -> anyhow::Result<()> {
        let lane = lane()?;
        assert_eq!(
            fields(lane),
            vec![("building_id", "building_id"), ("units", "units_json")]
        );
        let units =
            r#"[{"id":"u","official_price_history":[{"base_date":"20250101","price_won":7}]}]"#;
        let (key, bytes) = render(lane, "gold.unit_price", "999990000000000001", &row(units))?;
        // The key is the PNU then the building id; the document names both.
        assert_eq!(key, format!("9999900000100000000{BUILDING}"));
        assert_eq!(
            String::from_utf8(bytes.clone())?,
            format!(
                "{{\"schema_version\":\"{}\",\"pnu\":\"9999900000100000000\",\"source\":{{\"table\":\
                 \"gold.unit_price\",\"iceberg_snapshot_id\":\"999990000000000001\"}},\
                 \"building_id\":\"{BUILDING}\",\"units\":{units}}}",
                lane.document_schema_version
            )
        );
        let (_, again) = render(lane, "gold.unit_price", "999990000000000001", &row(units))?;
        assert_eq!(bytes, again);
        check(lane, &lane.document_schema_version, &bytes)
    }

    #[test]
    fn a_keyed_lane_refuses_a_row_or_a_document_without_its_suffix() -> anyhow::Result<()> {
        // A unit-price row without a building id, or with one outside the
        // contract's pattern (a slash would split the request path), has no key.
        let lane = lane()?;
        for bad in [
            JsonValue::Null,
            "".into(),
            "not-a-building".into(),
            format!("{BUILDING}/x").into(),
        ] {
            let mut row = row("[]");
            row.insert("building_id".to_owned(), bad.clone());
            assert!(key(lane, &row).is_err(), "{bad}");
            assert!(render(lane, "t", "1", &row).is_err(), "{bad}");
        }
        let (_, bytes) = render(lane, "t", "1", &row("[]"))?;
        let mut without: JsonValue = serde_json::from_slice(&bytes)?;
        without
            .as_object_mut()
            .context("a document is an object")?
            .insert("building_id".to_owned(), JsonValue::Null);
        assert!(check(
            lane,
            &lane.document_schema_version,
            &serde_json::to_vec(&without)?
        )
        .is_err());
        // A lane keyed by PNU alone keeps the PNU as its key.
        let zoning = ByPnuLane::named("parcel-zoning")?
            .and_then(ByPnuLane::pack_lane)
            .context("the contract names the zoning lane")?;
        assert!(zoning.key_suffix.is_none());
        assert_eq!(key(zoning, &row("[]"))?, "9999900000100000000");
        Ok(())
    }

    #[test]
    fn a_parcel_kind_carries_its_lineage_path_as_text_or_null() -> anyhow::Result<()> {
        // A column that is not `*_json` (the lineage path) goes out as its value.
        let lane = ByPnuLane::named("parcel-zoning")?
            .and_then(ByPnuLane::pack_lane)
            .context("the contract names the zoning lane")?;
        assert_eq!(
            fields(lane),
            vec![
                ("zonings", "zonings_json"),
                ("attached_via", "attached_via")
            ]
        );
        let mut row = row("[]");
        row.remove("units_json");
        row.insert("zonings_json".to_owned(), r#"[{"code":"x"}]"#.into());
        for (via, expected) in [
            (JsonValue::Null, "null"),
            (
                "9999900000100000001>split".into(),
                r#""9999900000100000001>split""#,
            ),
        ] {
            row.insert("attached_via".to_owned(), via);
            let (_, bytes) = render(lane, "gold.parcel_zoning", "1", &row)?;
            let text = String::from_utf8(bytes.clone())?;
            assert!(
                text.ends_with(&format!(
                    r#""zonings":[{{"code":"x"}}],"attached_via":{expected}}}"#
                )),
                "{text}"
            );
            check(lane, &lane.document_schema_version, &bytes)?;
        }
        row.insert(
            "attached_via".to_owned(),
            serde_json::json!(["not", "a", "scalar"]),
        );
        assert!(render(lane, "gold.parcel_zoning", "1", &row).is_err());
        Ok(())
    }

    /// A public auction document of `rounds` rounds of about `size` bytes: each its own text when
    /// `distinct`, so it does not compress, else all alike.
    fn auction(rounds: usize, size: usize, distinct: bool) -> anyhow::Result<Vec<u8>> {
        let rounds = (0..rounds)
            .map(|round| {
                // Random hex compresses to about half and no further.
                let mut state = if distinct { round as u64 } else { 0 };
                let text = (0..size.div_ceil(16))
                    .map(|_| {
                        state = state
                            .wrapping_add(0x9E37_79B9_7F4A_7C15)
                            .wrapping_mul(0xBF58_476D_1CE4_E5B9);
                        format!("{:016x}", state ^ (state >> 31))
                    })
                    .collect::<String>();
                serde_json::json!({
                    "cltr_mng_no": round.to_string(), "pbct_cdtn_no": 1,
                    "bid_ends_at": "2099-01-01T00:00:00.000Z", "item_name": text,
                })
            })
            .collect::<Vec<_>>();
        let mut row = row("[]");
        row.insert("attached_via".to_owned(), JsonValue::Null);
        row.insert(
            "public_auction_json".to_owned(),
            serde_json::json!({
                "rounds": rounds, "items": [{"cltr_mng_no": "0"}], "announcements": [],
                "source_datasets": ["synthetic"],
            })
            .to_string()
            .into(),
        );
        Ok(render(auctions()?, "gold.parcel_public_auction", "1", &row)?.1)
    }

    fn auctions() -> anyhow::Result<&'static PackLane> {
        ByPnuLane::named("parcel-public-auction")?
            .and_then(ByPnuLane::pack_lane)
            .context("the contract names the public auction lane")
    }

    #[test]
    fn a_document_too_large_for_one_request_loses_no_round_to_its_pages() -> anyhow::Result<()> {
        let lane = auctions()?;
        let budget = &section_pack_policy()?.read_path.request_cpu_budget;
        let small = auction(3, 1_000, true)?;
        assert_eq!(served(lane, small.clone())?, Served::Whole(small));
        // Past what a request may copy; then well within it and only long once unzipped.
        for (rounds, size, distinct) in [(300, 4_000, true), (600, 4_000, false)] {
            let whole = auction(rounds, size, distinct)?;
            let member = crate::by_pnu_pack::member_length(&whole)?;
            assert_eq!(
                u64::try_from(member)? > budget.document_max_bytes,
                distinct,
                "{member}"
            );
            assert!(u64::try_from(whole.len())? > budget.pages.inflated_max_bytes);
            let Served::Pages(pages) = served(lane, whole.clone())? else {
                anyhow::bail!("a document of {} bytes was not paged", whole.len());
            };
            let mut joined = Vec::new();
            for (page, index) in pages.iter().zip(1..) {
                // Every page is a document of the lane: its schema, its frame, its share.
                check(lane, &lane.document_schema_version, page)?;
                crate::schema_registry::hold_lane_document("parcel-public-auction", "page", page)?;
                let page: JsonValue = serde_json::from_slice(page)?;
                assert_eq!(
                    page["page"],
                    serde_json::json!({"index": index, "count": pages.len()})
                );
                joined.extend(
                    page["public_auction"]["rounds"]
                        .as_array()
                        .context("a page has its rounds")?
                        .clone(),
                );
            }
            let whole: JsonValue = serde_json::from_slice(&whole)?;
            assert_eq!(JsonValue::Array(joined), whole["public_auction"]["rounds"]);
        }
        Ok(())
    }

    #[test]
    fn a_round_no_page_holds_is_withheld_and_a_lane_without_pages_stays_whole() -> anyhow::Result<()>
    {
        let lane = auctions()?;
        let Served::Withheld { page, reason } = served(lane, auction(1, 900_000, true)?)? else {
            anyhow::bail!("a round larger than a page was not withheld");
        };
        crate::schema_registry::hold_lane_document("parcel-public-auction", "page", &page)?;
        let page: JsonValue = serde_json::from_slice(&page)?;
        assert_eq!(page["withheld"], reason.as_str());
        assert_eq!(page["public_auction"]["rounds"], serde_json::json!([]));
        // A lane whose schema declares no page is left whole for the writer to judge.
        let long = vec![b' '; 2_000_000];
        assert_eq!(served(self::lane()?, long.clone())?, Served::Whole(long));
        Ok(())
    }

    #[test]
    fn a_row_or_a_member_that_is_not_the_lanes_is_refused() -> anyhow::Result<()> {
        let lane = lane()?;
        assert!(render(lane, "t", "1", &row("not json")).is_err());
        let mut nameless = row("[]");
        nameless.remove("pnu");
        assert!(render(lane, "t", "1", &nameless).is_err());
        assert!(check(
            lane,
            &lane.document_schema_version,
            br#"{"schema_version":"other","pnu":"9999900000100000000"}"#
        )
        .is_err());
        let (_, bytes) = render(lane, "t", "1", &row("[]"))?;
        let mut without: JsonValue = serde_json::from_slice(&bytes)?;
        without
            .as_object_mut()
            .context("a document is an object")?
            .remove("units");
        assert!(check(
            lane,
            &lane.document_schema_version,
            &serde_json::to_vec(&without)?
        )
        .is_err());
        Ok(())
    }
}
