use std::{path::Path, sync::Arc};

use iceberg::spec::{NestedField, PrimitiveType, Type};

use lakehouse_domain::industrial_complex_lakehouse_contracts;
use lakehouse_infrastructure::iceberg_rest_catalog::IcebergSnapshotRef;
use wiremock::{
    matchers::{body_json, method, path, query_param},
    Mock, MockServer, ResponseTemplate,
};

use super::*;

mod cut_short;

/// A real contracted table, so the declaration's table names resolve against the one registry.
const TABLE: lakehouse_domain::TableName = lakehouse_domain::GOLD_BUILDING_PROFILE.table_name;
const LANE: &str = "oidc~lane";
const OPERATOR: &str = "oidc~operator";

fn declaration(tables: &[&str], lanes: Value) -> anyhow::Result<Declaration> {
    Ok(serde_json::from_value(json!({
        "warehouse": {
            "bucket": "synthetic-bucket",
            "region": "apac",
            "key_prefix": "tables",
            "layout": {"type": "full-hierarchy", "namespace": "{name}", "tabular": "{name}"},
            "delete_profile": {"type": "soft", "expiration-seconds": 604_800},
            "namespaces": ["silver", "gold"],
            "reason": "kept beside the fields, as the contract has it"
        },
        "tables": tables,
        "lanes": lanes,
        "operator": OPERATOR,
        "drift": "fail"
    }))?)
}

#[test]
fn a_declared_table_resolves_to_its_contract() -> anyhow::Result<()> {
    let declared = declaration(&[TABLE.as_str()], json!({LANE: {"write": [TABLE]}}))?;
    let contracts = validate(&declared)?;
    assert_eq!(contracts.len(), 1);
    assert_eq!(contracts[0].table_name, TABLE);
    Ok(())
}

/// The declaration the Lakekeeper stack hands the reconciler (infra/aws-lakekeeper/reconciler.tf: the prod
/// contract's warehouse, the generated declaration's tables and lanes) passes the reconciler's own checks (names,
/// namespaces, grants and each table's layout, `validate`), so what it would refuse fails a pull request, not a
/// release's apply. 2026-12-03: after the root switch every aws-apply stopped at
/// `gold.lineage_review_queue_versions`; 2026-12-04: a declared table's
/// `bucket(32, mgm_bldrgst_pk)` failed the prod reconcile. The declaration is generated before the tests run
/// (scripts/catalog/declared_definitions.py, CI's generate-declared step).
#[test]
fn the_generated_declaration_passes_the_reconcilers_checks() -> anyhow::Result<()> {
    let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config");
    let read = |name: &str| -> anyhow::Result<Value> {
        let path = config.join(name);
        let text = std::fs::read_to_string(&path).with_context(|| {
            format!(
                "{} (the declaration: scripts/catalog/declared_definitions.py generate)",
                path.display()
            )
        })?;
        Ok(serde_json::from_str(&text)?)
    };
    let generated = read("lakekeeper-declaration.v1.json")?;
    let prod = read("lakekeeper-prod.contract.json")?;
    let declared: Declaration = serde_json::from_value(json!({
        "warehouse": prod["warehouse"],
        "tables": generated["tables"],
        "lanes": generated["lanes"],
        "operator": OPERATOR,
        "drift": "fail",
        "protected_namespaces": prod["reconciler"]["protected_namespaces"]
    }))?;
    assert!(!declared.tables.is_empty());
    assert_eq!(validate(&declared)?.len(), declared.tables.len());
    assert!(!declared.lanes.is_empty());
    assert_eq!(
        declared_warehouse_grants(&declared),
        declared
            .lanes
            .keys()
            .map(|lane| ("describe".to_owned(), lane.clone()))
            .collect(),
        "a lane without it walks the whole warehouse on every connection"
    );
    Ok(())
}

/// The warehouse's own grants settle as a table's do: a new lane gets the rule's, a lane that holds
/// more loses it, and anyone else's is undeclared.
#[test]
fn every_lane_holds_describe_on_the_warehouse_and_no_more() -> anyhow::Result<()> {
    let declared = declaration(&[TABLE.as_str()], json!({LANE: {}, "oidc~new": {}}))?;
    let grant = |kind: &str, who: &str| (kind.to_owned(), who.to_owned());
    let live: BTreeSet<Grant> = [
        grant("ownership", OPERATOR),
        grant("describe", LANE),
        grant("select", LANE),
        grant("describe", "oidc~other"),
    ]
    .into();
    let (missing, revoke, undeclared) =
        grant_changes(&live, &declared_warehouse_grants(&declared), &declared);
    assert_eq!(missing, vec![grant("describe", "oidc~new")]);
    assert_eq!(revoke, vec![grant("select", LANE)]);
    assert_eq!(undeclared, vec![grant("describe", "oidc~other")]);
    Ok(())
}

/// More lanes than one `OpenFGA` write takes are sent in several, none lost.
#[test]
fn a_request_holds_at_most_a_hundred_grants() {
    let grants: Vec<Grant> = (0..119)
        .map(|lane| ("describe".to_owned(), format!("oidc~{lane}")))
        .collect();
    let sizes: Vec<usize> = grant_requests("writes", &grants)
        .iter()
        .map(|request| request["writes"].as_array().map_or(0, Vec::len))
        .collect();
    assert_eq!(sizes, vec![100, 19]);
    assert!(grant_requests("deletes", &[]).is_empty());
}

/// Gold, which the serving bakes pin, is protected (W142b, coordinator 2026-12-16); Silver is not, and
/// a protected namespace the warehouse does not declare is refused before anything is made.
#[test]
fn only_the_tables_of_a_protected_namespace_are_protected() -> anyhow::Result<()> {
    let mut declared = declaration(&[TABLE.as_str()], json!({}))?;
    assert!(!declared.protects(TABLE.as_str()));
    declared.protected_namespaces = vec!["gold".to_owned()];
    assert!(declared.protects(TABLE.as_str()));
    assert!(!declared.protects("silver.building_profile"));
    assert!(!declared.protects("golden.x"));
    validate(&declared)?;
    declared.protected_namespaces = vec!["bronze".to_owned()];
    assert!(validate(&declared).is_err());
    Ok(())
}

#[test]
fn a_declaration_outside_the_contracts_or_its_namespaces_is_refused() -> anyhow::Result<()> {
    assert!(validate(&declaration(&["gold.no_such_table_99999"], json!({}))?).is_err());
    assert!(validate(&declaration(&["bronze.building_profile"], json!({}))?).is_err());
    assert!(validate(&declaration(
        &[TABLE.as_str()],
        json!({LANE: {"write": ["gold.other"]}})
    )?)
    .is_err());
    assert!(validate(&declaration(
        &[TABLE.as_str()],
        json!({LANE: {"modify": [TABLE]}})
    )?)
    .is_err());
    Ok(())
}

#[test]
fn missing_grants_are_made_and_undeclared_ones_are_drift_but_the_operators_are_neither(
) -> anyhow::Result<()> {
    let declared = declaration(&[TABLE.as_str()], json!({LANE: {"select": [TABLE]}}))?;
    let live: BTreeSet<Grant> = [
        ("ownership".to_owned(), OPERATOR.to_owned()),
        ("write".to_owned(), "oidc~other".to_owned()),
    ]
    .into();
    let (missing, revoke, extra) = grant_changes(
        &live,
        &declared_grants(&declared, TABLE.as_str()),
        &declared,
    );
    assert_eq!(missing, vec![("select".to_owned(), LANE.to_owned())]);
    assert!(revoke.is_empty());
    assert_eq!(extra, vec![("write".to_owned(), "oidc~other".to_owned())]);
    assert!(declared_grants(&declared, "gold.other").is_empty());
    Ok(())
}

/// 2026-12-15 (W136): two lanes whose host twins left declared only `write` on the table they load,
/// no longer `select` too, and the deploy failed on the select still live. A declared lane's grant
/// its declaration dropped is taken back; it is no drift.
#[test]
fn a_grant_a_declared_lane_no_longer_declares_is_taken_back() -> anyhow::Result<()> {
    let declared = declaration(&[TABLE.as_str()], json!({LANE: {"write": [TABLE]}}))?;
    let live: BTreeSet<Grant> = [
        ("select".to_owned(), LANE.to_owned()),
        ("write".to_owned(), LANE.to_owned()),
    ]
    .into();
    let (missing, revoke, extra) = grant_changes(
        &live,
        &declared_grants(&declared, TABLE.as_str()),
        &declared,
    );
    assert!(missing.is_empty());
    assert_eq!(revoke, vec![("select".to_owned(), LANE.to_owned())]);
    assert!(extra.is_empty());
    Ok(())
}

/// 2026-12-21 and 2026-12-24: the deploy that stopped declaring a lane deleted its client, and its grants stayed in
/// Lakekeeper as drift that failed every apply until a list by hand named it. No principal's grants outlive its
/// declaration now, but the operator's own and a role's.
#[test]
fn an_undeclared_principals_grants_are_taken_back() -> anyhow::Result<()> {
    let declared = declaration(&[TABLE.as_str()], json!({LANE: {"select": [TABLE]}}))?;
    let grant = |kind: &str, who: &str| (kind.to_owned(), who.to_owned());
    let live: BTreeSet<Grant> = [
        grant("ownership", OPERATOR),
        grant("select", LANE),
        grant("select", "oidc~gone"),
        grant("select", "role:\"by hand\""),
    ]
    .into();
    let (missing, revoke, undeclared) = grant_changes(
        &live,
        &declared_grants(&declared, TABLE.as_str()),
        &declared,
    );
    assert!(missing.is_empty() && revoke.is_empty());
    let on = |grants| Undeclared {
        path: "/table".to_owned(),
        what: TABLE.to_string(),
        grants,
    };
    let (take, leave) = taken_back(DriftMode::Fail, vec![on(undeclared.clone())]);
    assert_eq!(take[0].grants, vec![grant("select", "oidc~gone")]);
    assert_eq!(leave[0].grants, vec![grant("select", "role:\"by hand\"")]);
    let (take, leave) = taken_back(DriftMode::Report, vec![on(undeclared)]);
    assert!(take.is_empty(), "a stack that only reports changes nothing");
    assert_eq!(leave[0].grants.len(), 2);
    Ok(())
}

/// 2026-12-25: four collectors stopped reading the catalog in one deploy, and a limit of three at once failed it.
#[test]
fn many_principals_grants_are_taken_back_at_once() {
    let on = |lane: usize| Undeclared {
        path: format!("/table/{lane}"),
        what: format!("silver.t{lane}"),
        grants: vec![("select".to_owned(), format!("oidc~{lane}"))],
    };
    let (take, leave) = taken_back(DriftMode::Fail, (0..9).map(on).collect());
    assert_eq!(take.iter().map(|on| on.grants.len()).sum::<usize>(), 9);
    assert!(leave.iter().all(|on| on.grants.is_empty()));
}

/// A pin is granted as Lakekeeper's `write` (2026-12-10: six by-PNU bakes holding select alone were
/// refused 403 on the tag that pins the Gold they serve), so a live write is no drift.
#[test]
fn a_pin_is_a_lakekeeper_write() -> anyhow::Result<()> {
    let declared = declaration(
        &[TABLE.as_str()],
        json!({LANE: {"select": [TABLE], "pin": [TABLE]}}),
    )?;
    assert!(validate(&declared).is_ok());
    let grants = declared_grants(&declared, TABLE.as_str());
    let expected: BTreeSet<Grant> = [
        ("select".to_owned(), LANE.to_owned()),
        ("write".to_owned(), LANE.to_owned()),
    ]
    .into();
    assert_eq!(grants, expected);
    let (missing, revoke, extra) = grant_changes(&expected, &grants, &declared);
    assert!(missing.is_empty() && revoke.is_empty() && extra.is_empty());
    Ok(())
}

#[test]
fn a_table_read_for_its_release_mark_is_a_lakekeeper_select() -> anyhow::Result<()> {
    let declared = declaration(&[TABLE.as_str()], json!({LANE: {"mark": [TABLE]}}))?;
    assert!(validate(&declared).is_ok());
    let expected = BTreeSet::from([("select".to_owned(), LANE.to_owned())]);
    assert_eq!(declared_grants(&declared, TABLE.as_str()), expected);
    Ok(())
}

#[test]
fn a_table_shaped_as_its_contract_has_no_schema_drift_and_another_shape_has() -> anyhow::Result<()>
{
    let contract = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == TABLE)
        .context("the contract")?;
    let (schema, _, _) = contract_layout(contract)?;
    assert_eq!(schema_drift(&schema, &schema), None);
    let other = Schema::builder()
        .with_fields(vec![Arc::new(NestedField::optional(
            1,
            "id",
            Type::Primitive(PrimitiveType::Long),
        ))])
        .build()?;
    assert!(schema_drift(&other, &schema).is_some());
    Ok(())
}

fn columns(fields: &[(&str, bool)]) -> anyhow::Result<Schema> {
    let fields: Vec<NestedFieldRef> = fields
        .iter()
        .zip(1_i32..)
        .map(|((name, required), id)| {
            Arc::new(NestedField::new(
                id,
                *name,
                Type::Primitive(PrimitiveType::String),
                *required,
            ))
        })
        .collect();
    Ok(Schema::builder().with_fields(fields).build()?)
}

/// Each column of `schema`: (field id, name).
fn ids(schema: &Schema) -> Vec<(i32, &str)> {
    schema
        .as_struct()
        .fields()
        .iter()
        .map(|field| (field.id, field.name.as_str()))
        .collect()
}

/// On Lakekeeper: the reconciler adds each optional
/// primitive column at the contract's place, the live columns keeping their field ids and the
/// added ones taking ids after the table's last; a required, nested, reordered or retyped column
/// is a rebuild's (W138: the bridge's `method` sits between two live columns).
#[test]
fn the_reconciler_adds_optional_columns_at_their_declared_place() -> anyhow::Result<()> {
    let live = columns(&[("key", true), ("value", false)])?;
    let appended = columns(&[("key", true), ("value", false), ("row_state", false)])?;
    let (schema, evolution) =
        evolved_schema(&live, &appended, 7, &[])?.context("an appended column")?;
    assert_eq!(evolution.added, ["row_state"]);
    assert_eq!(ids(&schema), [(1, "key"), (2, "value"), (8, "row_state")]);
    let between = columns(&[
        ("key", true),
        ("method", false),
        ("value", false),
        ("row_state", false),
    ])?;
    let (schema, evolution) =
        evolved_schema(&live, &between, 2, &[])?.context("columns between")?;
    assert_eq!(evolution.added, ["method", "row_state"]);
    assert_eq!(
        ids(&schema),
        [(1, "key"), (3, "method"), (2, "value"), (4, "row_state")]
    );
    assert_eq!(schema_drift(&schema, &between), None);
    assert!(evolved_schema(&live, &live, 2, &[])?.is_none());
    let required = columns(&[("key", true), ("value", false), ("row_state", true)])?;
    assert!(evolved_schema(&live, &required, 2, &[])?.is_none());
    let reordered = columns(&[("value", false), ("key", true)])?;
    assert!(evolved_schema(&live, &reordered, 2, &[])?.is_none());
    let retyped = columns(&[("key", true), ("value", true), ("row_state", false)])?;
    assert!(evolved_schema(&live, &retyped, 2, &[])?.is_none());
    let nested = Schema::builder()
        .with_fields(vec![
            Arc::new(NestedField::required(
                1,
                "key",
                Type::Primitive(PrimitiveType::String),
            )),
            Arc::new(NestedField::optional(
                3,
                "codes",
                Type::List(iceberg::spec::ListType::new(Arc::new(
                    NestedField::list_element(4, Type::Primitive(PrimitiveType::String), false),
                ))),
            )),
            Arc::new(NestedField::optional(
                2,
                "value",
                Type::Primitive(PrimitiveType::String),
            )),
        ])
        .build()?;
    assert!(evolved_schema(&live, &nested, 2, &[])?.is_none());
    Ok(())
}

/// A live column the contract dropped is left out of the
/// schema, the others keeping their field ids and the table's last column id staying, so no id is
/// given again; Iceberg's `deleteColumn`, which takes a required column as it takes an optional one. An
/// identifier field stays a rebuild's, one the table's layout reads stays until that no longer does, and a dropped
/// column the contract names again elsewhere is a reorder, not a removal (the real transaction Gold's 본번 group column).
#[test]
fn the_reconciler_removes_a_column_the_contract_dropped() -> anyhow::Result<()> {
    let live = columns(&[("key", true), ("group", false), ("value", false)])?;
    let dropped = columns(&[("key", true), ("value", false)])?;
    let (schema, evolution) =
        evolved_schema(&live, &dropped, 3, &[])?.context("a dropped column")?;
    assert_eq!(evolution.removed, ["group"]);
    assert!(evolution.added.is_empty() && evolution.optional.is_empty());
    assert_eq!(ids(&schema), [(1, "key"), (3, "value")]);
    assert_eq!(schema_drift(&schema, &dropped), None);
    let replaced = columns(&[("key", true), ("value", false), ("row_state", false)])?;
    let (schema, evolution) =
        evolved_schema(&live, &replaced, 3, &[])?.context("dropped and added")?;
    assert_eq!(
        (evolution.added, evolution.removed),
        (vec!["row_state".to_owned()], vec!["group".to_owned()])
    );
    assert_eq!(ids(&schema), [(1, "key"), (3, "value"), (4, "row_state")]);
    assert!(evolved_schema(&live, &dropped, 3, &[2])?.is_none());
    let (schema, evolution) =
        evolved_schema(&live, &replaced, 3, &[2])?.context("added while the order reads one")?;
    assert_eq!((evolution.added.len(), evolution.removed.len()), (1, 0));
    assert_eq!(
        ids(&schema),
        [(1, "key"), (3, "value"), (4, "row_state"), (2, "group")]
    );
    let without_key = columns(&[("value", false)])?;
    let (schema, evolution) =
        evolved_schema(&live, &without_key, 3, &[])?.context("a required column dropped")?;
    assert_eq!(evolution.removed, ["key", "group"]);
    assert_eq!(ids(&schema), [(3, "value")]);
    let identified = Schema::builder()
        .with_fields(live.as_struct().fields().to_vec())
        .with_identifier_field_ids([1])
        .build()?;
    assert!(evolved_schema(&identified, &without_key, 3, &[])?.is_none());
    let reordered = columns(&[("key", true), ("value", false), ("group", false)])?;
    assert!(evolved_schema(&live, &reordered, 3, &[])?.is_none());
    Ok(())
}

/// A renamed column keeps its field id, so the sort order that reads it stands; once renamed it is left, and a name
/// another column holds is not taken. Iceberg's `renameColumn`.
#[test]
fn the_reconciler_renames_a_column_under_its_field_id_once() -> anyhow::Result<()> {
    let live = columns(&[("lot", true), ("building", true), ("value", false)])?;
    let declared = columns(&[("lot", true), ("address", true), ("value", false)])?;
    let renames = BTreeMap::from([("building".to_owned(), "address".to_owned())]);
    assert!(evolved_schema(&live, &declared, 3, &[2])?.is_none());
    let (named, names) = renamed_schema(&live, Some(&renames))?;
    assert_eq!(names, ["address"]);
    assert_eq!(ids(&named), [(1, "lot"), (2, "address"), (3, "value")]);
    assert_eq!(schema_drift(&named, &declared), None);
    assert!(renamed_schema(&named, Some(&renames))?.1.is_empty());
    let taken = columns(&[("building", true), ("address", false)])?;
    assert!(renamed_schema(&taken, Some(&renames))?.1.is_empty());
    Ok(())
}

/// A required live column the contract has optional
/// is made optional under its field id, as Iceberg's `makeColumnOptional`; the unit price's
/// `dong_name`·`ho_name` are NULL where the source names none. Optional to required stays a
/// rebuild's, and an identifier field stays required.
#[test]
fn the_reconciler_makes_a_required_column_optional_under_its_field_id() -> anyhow::Result<()> {
    let live = columns(&[("key", true), ("name", true), ("value", false)])?;
    let relaxed = columns(&[("key", true), ("name", false), ("value", false)])?;
    let (schema, evolution) =
        evolved_schema(&live, &relaxed, 3, &[])?.context("a column made optional")?;
    assert_eq!(evolution.optional, ["name"]);
    assert!(evolution.added.is_empty());
    assert_eq!(ids(&schema), [(1, "key"), (2, "name"), (3, "value")]);
    assert_eq!(schema_drift(&schema, &relaxed), None);
    let with_added = columns(&[
        ("key", true),
        ("name", false),
        ("value", false),
        ("row_state", false),
    ])?;
    let (schema, evolution) = evolved_schema(&live, &with_added, 3, &[])?.context("both")?;
    assert_eq!(
        (evolution.added, evolution.optional),
        (vec!["row_state".to_owned()], vec!["name".to_owned()])
    );
    assert_eq!(schema_drift(&schema, &with_added), None);
    let now_required = columns(&[("key", true), ("name", true), ("value", true)])?;
    assert!(evolved_schema(&live, &now_required, 3, &[])?.is_none());
    let identified = Schema::builder()
        .with_fields(live.as_struct().fields().to_vec())
        .with_identifier_field_ids([2])
        .build()?;
    assert!(evolved_schema(&identified, &relaxed, 3, &[])?.is_none());
    Ok(())
}

/// A rebuild names a declared table.
#[test]
fn a_rebuild_of_a_table_the_declaration_does_not_hold_is_refused() -> anyhow::Result<()> {
    let mut declared = declaration(&[TABLE.as_str()], json!({LANE: {"write": [TABLE]}}))?;
    declared
        .rebuild
        .insert(TABLE.to_string(), "2099-01-01".to_owned());
    validate(&declared)?;
    declared
        .rebuild
        .insert("gold.not_declared".to_owned(), "2099-01-01".to_owned());
    assert!(validate(&declared).is_err());
    Ok(())
}

/// A retired table is one the declaration no longer holds.
#[test]
fn a_retired_table_that_is_still_declared_is_refused() -> anyhow::Result<()> {
    let mut declared = declaration(&[TABLE.as_str()], json!({LANE: {"write": [TABLE]}}))?;
    declared.retired.push("gold.no_longer_declared".to_owned());
    validate(&declared)?;
    declared.retired.push(TABLE.to_string());
    assert!(validate(&declared).is_err());
    Ok(())
}

/// Only by its name: a Gold table, or a Silver table no lane ever filled.
#[test]
fn a_table_is_retired_by_its_name_and_never_from_bronze_or_a_filled_silver() -> anyhow::Result<()> {
    let mut declared = declaration(&[TABLE.as_str()], json!({LANE: {"write": [TABLE]}}))?;
    declared.retired.push("gold.no_longer_declared".to_owned());
    assert!(retires(&declared, "gold.no_longer_declared", Some(7)));
    for unnamed in [
        "gold.another",
        "gold.no_longer_declared__current",
        TABLE.as_str(),
    ] {
        assert!(
            !retires(&declared, unnamed, Some(0)),
            "{unnamed} is not named"
        );
    }
    declared.retired.push("silver.never_filled".to_owned());
    validate(&declared)?;
    assert!(retires(&declared, "silver.never_filled", Some(0)));
    for rows in [Some(1), None] {
        assert!(
            !retires(&declared, "silver.never_filled", rows),
            "{rows:?}: kept"
        );
    }
    declared.retired.push("bronze.kept".to_owned());
    assert!(validate(&declared).is_err());
    assert!(!retires(&declared, "bronze.kept", Some(0)));
    Ok(())
}

/// A retired tag comes off by how its name begins, no other and no branch, and none a reader keeps a snapshot by is
/// retired.
#[test]
fn a_retired_tag_comes_off_and_no_readers_is_one() -> anyhow::Result<()> {
    let at = |snapshot_id, kind: &str| IcebergSnapshotRef {
        snapshot_id,
        kind: kind.to_owned(),
    };
    let refs = |names: &[(&str, IcebergSnapshotRef)]| IcebergSnapshotRefs {
        table_name: TABLE.to_string(),
        refs: names
            .iter()
            .map(|(name, at)| ((*name).to_owned(), at.clone()))
            .collect(),
        snapshot_ids: std::iter::once(7).collect(),
    };
    let kept = [
        ("main", at(7, "branch")),
        ("retired-branch", at(7, "branch")),
        ("served-synthetic", at(7, "tag")),
    ];
    let retired = ["retired-".to_owned()];
    assert!(untagged(TABLE, &refs(&kept), &retired).is_none());
    let tagged = [&kept[..], &[("retired-2099-01", at(7, "tag"))]].concat();
    let (tags, change) =
        untagged(TABLE, &refs(&tagged), &retired).context("the table holds a retired tag")?;
    assert_eq!(tags, ["retired-2099-01"]);
    assert_eq!(
        (change.requirements, change.updates),
        (
            vec![
                json!({"type": "assert-ref-snapshot-id", "ref": "retired-2099-01", "snapshot-id": 7})
            ],
            vec![json!({"action": "remove-snapshot-ref", "ref-name": "retired-2099-01"})]
        )
    );
    let contract: Value = serde_json::from_str(MAINTENANCE_CONTRACT)?;
    let readers = contract["snapshot_expiry"]["reader_pins"]["tags"]
        .as_object()
        .context("the contract names the readers' tags")?;
    for begins in retired_tags()? {
        assert!(
            !begins.is_empty()
                && !readers
                    .keys()
                    .any(|tag| tag.starts_with(begins.as_str()) || begins.starts_with(tag.as_str())),
            "{begins:?} is a reader's"
        );
    }
    Ok(())
}

/// The run is cut after the protection came off: the drop fails, the table stays, and the next run ends it.
#[tokio::test]
async fn a_drop_cut_after_the_protection_came_off_is_ended_by_the_next_run() -> anyhow::Result<()> {
    let server = MockServer::start().await;
    let protection = protection_path("warehouse", "table");
    let table = "/catalog/v1/prefix/namespaces/gold/tables/no_longer_declared";
    Mock::given(method("GET"))
        .and(path("/catalog/v1/config"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"overrides": {"prefix": "prefix"}})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(protection.as_str()))
        .and(body_json(json!({"protected": false})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"protected": false})))
        .expect(2)
        .mount(&server)
        .await;
    let dropped = |status: u16| {
        Mock::given(method("DELETE"))
            .and(path(table))
            .and(query_param("purgeRequested", "true"))
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
    };
    dropped(503).up_to_n_times(1).mount(&server).await;
    dropped(204).mount(&server).await;
    let api = Management {
        http: reqwest::Client::new(),
        base: server.uri(),
        jwt: "synthetic".to_owned(),
    };
    let run = || drop_retired(&api, "bucket", "gold", "no_longer_declared", &protection);
    assert!(
        run().await.is_err(),
        "the cut run fails, it does not pass over the table"
    );
    run().await?;
    server.verify().await;
    Ok(())
}

#[test]
fn a_warehouse_as_declared_has_no_drift_and_another_key_prefix_has() -> anyhow::Result<()> {
    let declared = declaration(&[], json!({}))?;
    let mut live = json!({
        "storage-profile": {
            "type": "s3", "bucket": "synthetic-bucket", "region": "apac", "key-prefix": "tables",
            "storage-layout": {"type": "full-hierarchy", "namespace": "{name}", "tabular": "{name}"}
        },
        "delete-profile": {"type": "soft", "expiration-seconds": 604_800}
    });
    assert!(warehouse_drift(&live, &declared.warehouse).is_empty());
    live["storage-profile"]["key-prefix"] = json!("elsewhere");
    let drift = warehouse_drift(&live, &declared.warehouse);
    assert_eq!(drift.len(), 1, "{drift:?}");
    assert!(drift[0].starts_with("storage-profile.key-prefix"));
    Ok(())
}

/// A layout of its own is the one warehouse drift the reconciler sets (the profile's update), not refuses: the
/// tabular layout became {name}-{uuid} (coordinator 2026-12-04, upstream storage-layout v0.15.1), so a table made
/// again never meets the place of the dropped one waiting for its expiry.
#[test]
fn a_layout_drift_alone_is_set_and_any_other_drift_is_reported() -> anyhow::Result<()> {
    let declared = declaration(&[], json!({}))?;
    let mut live = json!({
        "storage-profile": {
            "type": "s3", "bucket": "synthetic-bucket", "region": "apac", "key-prefix": "tables",
            "storage-layout": {"type": "full-hierarchy", "namespace": "{name}", "tabular": "{name}-{uuid}"}
        },
        "delete-profile": {"type": "soft", "expiration-seconds": 604_800}
    });
    let drift = warehouse_drift(&live, &declared.warehouse);
    assert!(
        !drift.is_empty() && drift.iter().all(|line| line.starts_with(LAYOUT_DRIFT)),
        "{drift:?}"
    );
    live["storage-profile"]["key-prefix"] = json!("elsewhere");
    let drift = warehouse_drift(&live, &declared.warehouse);
    assert!(
        !drift.iter().all(|line| line.starts_with(LAYOUT_DRIFT)),
        "{drift:?}"
    );
    Ok(())
}

#[test]
fn the_warehouse_request_needs_all_four_parts_of_the_credential() -> anyhow::Result<()> {
    let declared = declaration(&[], json!({}))?;
    assert!(warehouse_request(&declared.warehouse, "account:key:secret").is_err());
    assert!(warehouse_request(&declared.warehouse, "account::secret:token").is_err());
    let request = warehouse_request(&declared.warehouse, "acct99999:key:secret:token")?;
    assert_eq!(
        request["storage-profile"]["endpoint"],
        "https://acct99999.r2.cloudflarestorage.com"
    );
    assert_eq!(request["storage-profile"]["key-prefix"], "tables");
    Ok(())
}

/// Every declared table holds the contract's retention and target size. One it
/// lacks is set, as a missing table is made; one held at another value is drift.
#[test]
fn a_declared_property_missing_is_set_and_one_held_otherwise_is_drift() -> anyhow::Result<()> {
    let declared = declared_properties()?;
    assert_eq!(
        declared
            .get("history.expire.min-snapshots-to-keep")
            .map(String::as_str),
        Some("1")
    );
    let live = HashMap::from([
        (
            "history.expire.min-snapshots-to-keep".to_owned(),
            "5".to_owned(),
        ),
        ("write.format.default".to_owned(), "parquet".to_owned()),
    ]);
    let (missing, drift) = property_changes(&live, &declared);
    assert_eq!(
        missing.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "history.expire.max-snapshot-age-ms",
            "write.target-file-size-bytes"
        ]
    );
    assert_eq!(
        drift,
        ["property history.expire.min-snapshots-to-keep is 5, declared 1"]
    );
    let (missing, drift) = property_changes(&declared.clone().into_iter().collect(), &declared);
    assert!(missing.is_empty() && drift.is_empty());
    Ok(())
}

/// A declared table dropped by mistake comes back with its rows by the next apply (W142b): the newest
/// dropped table of each name, never a view, and a name dropped twice is the later drop.
#[test]
fn the_newest_dropped_table_of_each_name_is_the_one_brought_back() -> anyhow::Result<()> {
    let listed: Vec<Deleted> = serde_json::from_value(json!([
        {"id": "00000000-0000-0000-0000-000000000001", "name": "building_profile", "namespace": ["gold"],
         "typ": "table", "deleted-at": "2099-01-01T00:00:00Z"},
        {"id": "00000000-0000-0000-0000-000000000002", "name": "building_profile", "namespace": ["gold"],
         "typ": "table", "deleted-at": "2099-01-02T00:00:00+00:00"},
        {"id": "00000000-0000-0000-0000-000000000003", "name": "building_profile_view", "namespace": ["gold"],
         "typ": "view", "deleted-at": "2099-01-03T00:00:00Z"}
    ]))?;
    let newest = newest_deleted(listed);
    assert_eq!(newest.keys().collect::<Vec<_>>(), vec![TABLE.as_str()]);
    assert_eq!(
        newest[TABLE.as_str()].id,
        "00000000-0000-0000-0000-000000000002"
    );
    Ok(())
}

#[test]
fn the_declaration_arrives_gzipped_and_base64() -> anyhow::Result<()> {
    use base64::Engine as _;
    use std::io::Write as _;
    let text = json!({
        "warehouse": {
            "bucket": "synthetic-bucket", "region": "apac", "key_prefix": "tables",
            "layout": {}, "delete_profile": {}, "namespaces": ["gold"]
        },
        "tables": [TABLE.to_string()],
        "lanes": {LANE: {"write": [TABLE.to_string()]}},
        "operator": OPERATOR,
        "drift": "fail"
    })
    .to_string();
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gzip.write_all(text.as_bytes())?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(gzip.finish()?);
    let declared = read_declaration(&encoded)?;
    assert_eq!(declared.tables, vec![TABLE.to_string()]);
    assert_eq!(declared.operator, OPERATOR);
    assert!(
        read_declaration(&text).is_err(),
        "plain JSON is refused, not half-read"
    );
    Ok(())
}
