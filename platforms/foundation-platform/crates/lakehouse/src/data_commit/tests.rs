//! The committer's own pieces: the upload in parts and the batch record.

use super::*;

/// A `FileWrite` that keeps the size of every request it was handed.
#[derive(Default)]
struct Requests {
    sizes: Vec<usize>,
    body: Vec<u8>,
    closed: bool,
}

#[async_trait]
impl FileWrite for Requests {
    async fn write(&mut self, bs: Bytes) -> iceberg::Result<()> {
        self.sizes.push(bs.len());
        self.body.extend_from_slice(&bs);
        Ok(())
    }

    async fn close(&mut self) -> iceberg::Result<iceberg::io::FileMetadata> {
        self.closed = true;
        Ok(iceberg::io::FileMetadata {
            size: u64::try_from(self.body.len()).unwrap_or(u64::MAX),
        })
    }
}

fn payload(length: usize) -> Vec<u8> {
    (0..length)
        .map(|at| u8::try_from(at % 251).unwrap_or(0))
        .collect()
}

#[tokio::test]
async fn a_file_larger_than_a_part_goes_up_in_equal_parts_and_a_short_last_one(
) -> anyhow::Result<()> {
    for (length, sizes) in [
        (2_560, vec![1_024_usize, 1_024, 512]),
        (2_048, vec![1_024, 1_024]),
        (100, vec![100]),
    ] {
        let mut requests = Requests::default();
        let written = upload_in_parts(&mut requests, payload(length).as_slice(), 1_024).await?;
        assert_eq!(written, u64::try_from(length)?);
        assert_eq!(
            requests.sizes, sizes,
            "no request is longer than a part, none empty"
        );
        assert_eq!(requests.body, payload(length));
        assert!(requests.closed);
    }
    Ok(())
}

#[tokio::test]
async fn the_parts_make_the_whole_file_through_the_file_io() -> anyhow::Result<()> {
    let file_io = iceberg::io::FileIO::new_with_memory();
    let target = "memory://staged/elevator-installation-synthetic.parquet";
    let body = payload(5 * 1_024 + 7);
    let mut writer = file_io.new_output(target)?.writer().await?;
    upload_in_parts(writer.as_mut(), body.as_slice(), 1_024).await?;
    assert_eq!(file_io.new_input(target)?.read().await?.to_vec(), body);
    Ok(())
}

#[test]
fn the_batch_record_is_what_the_spark_path_writes() -> anyhow::Result<()> {
    // lakehouse_ingest.ingest_batch_token(["b", "a"]) == sha256("a\nb")
    let batch = batch_identities(&["b".to_owned(), "a".to_owned(), "a".to_owned()])?;
    assert_eq!(batch, ["a", "b"]);
    assert_eq!(
        batch_token(&batch),
        "7e18f737311b2dc3b2f269dd78396b0351f14fb66efa879f768cb23181883c78"
    );
    assert!(batch_identities(&[]).is_err());
    assert!(batch_identities(&["a,b".to_owned()]).is_err());
    Ok(())
}

/// `silver.industrial_complex` carries decimal(18,2) and decimal(5,2) columns: a staged
/// file's unscaled integer must carry the column's own precision and scale, and its bounds turn
/// from Parquet's little-endian integer into Iceberg's big-endian unscaled value.
#[test]
fn a_decimal_column_holds_only_its_own_precision_and_scale() -> anyhow::Result<()> {
    use parquet::schema::{parser::parse_message_type, types::SchemaDescriptor};

    let schema = parse_message_type(
        "message staged { optional int64 area (DECIMAL(18,2)); optional int32 percent (DECIMAL(5,2));              optional int64 other (DECIMAL(18,3)); optional int64 count; }",
    )?;
    let descriptor = SchemaDescriptor::new(Arc::new(schema));
    let decimal = |precision, scale| PrimitiveType::Decimal { precision, scale };
    assert!(holds(&descriptor.column(0), &decimal(18, 2)));
    assert!(holds(&descriptor.column(1), &decimal(5, 2)));
    assert!(!holds(&descriptor.column(2), &decimal(18, 2)));
    assert!(!holds(&descriptor.column(3), &decimal(18, 2)));
    assert!(!holds(&descriptor.column(0), &PrimitiveType::Long));
    assert_eq!(iceberg_type("decimal(18,2)")?, decimal(18, 2));
    assert!(iceberg_type("decimal(18)").is_err());

    let area = statistic_datum(&123_450_i64.to_le_bytes(), &decimal(18, 2))
        .context("a decimal(18,2) bound")?;
    assert_eq!(area.literal(), &PrimitiveLiteral::Int128(123_450));
    let percent =
        statistic_datum(&(-1_i32).to_le_bytes(), &decimal(5, 2)).context("a decimal(5,2) bound")?;
    assert_eq!(percent.literal(), &PrimitiveLiteral::Int128(-1));
    assert!(statistic_datum(&[0; 3], &decimal(5, 2)).is_none());
    Ok(())
}

/// `gold.parcel_boundary` keeps each parcel's geometry as WKB bytes
/// (`binary`): the table is created with an Iceberg binary column, a staged `DuckDB` BLOB
/// (bytes with no annotation) holds it and a text column does not, and no bound is recorded.
#[test]
fn a_binary_column_is_bytes_with_no_annotation_and_records_no_bounds() -> anyhow::Result<()> {
    use parquet::data_type::ByteArray;
    use parquet::schema::{parser::parse_message_type, types::SchemaDescriptor};

    let schema = parse_message_type(
        "message staged { required binary geometry_wkb; optional binary pnu (UTF8); }",
    )?;
    let descriptor = SchemaDescriptor::new(Arc::new(schema));
    assert_eq!(iceberg_type("binary")?, PrimitiveType::Binary);
    assert!(holds(&descriptor.column(0), &PrimitiveType::Binary));
    assert!(!holds(&descriptor.column(1), &PrimitiveType::Binary));
    assert!(!holds(&descriptor.column(0), &PrimitiveType::String));

    let statistics = Statistics::new(
        Some(ByteArray::from(vec![1_u8, 2])),
        Some(ByteArray::from(vec![9_u8; 4_096])),
        None,
        Some(0),
        false,
    );
    assert!(bounds_of(&statistics, &PrimitiveType::Binary).is_none());
    assert!(bounds_of(&statistics, &PrimitiveType::String).is_some());

    // The creation the first shadow build refused (2026-11-22 18:11Z).
    let served = lakehouse_domain::industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == "gold.parcel_boundary")
        .context("the served parcel boundaries' versions contract")?;
    let (schema, _, _) = contract_layout(served)?;
    let geometry = schema
        .field_by_name("geometry_wkb")
        .context("its geometry column")?;
    assert_eq!(*geometry.field_type, Type::Primitive(PrimitiveType::Binary));
    Ok(())
}

/// Every contracted table a writer writes lays out: its partition transforms and sort columns name its
/// columns (incident: the first Lakekeeper reconcile of B2's tables, 2026-12-04, read
/// `bucket(32, mgm_bldrgst_pk)` as a column and failed the prod apply). A planned table with no writer
/// (`Unwritten`) is laid out by the reconciler's own check when a declaration first names it.
#[test]
fn every_written_table_has_a_layout_and_a_bucket_is_iceberg_s_bucket() -> anyhow::Result<()> {
    for contract in lakehouse_domain::industrial_complex_lakehouse_contracts() {
        if matches!(
            contract.row_versions,
            lakehouse_domain::LakehouseRowVersions::Unwritten { .. }
        ) {
            continue;
        }
        contract_layout(contract).with_context(|| contract.table_name)?;
    }
    let area = lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(
        "silver.building_register_unit_area",
    )
    .context("the unit area table has a contract")?;
    let (_, partition, _) = contract_layout(area)?;
    let fields = partition
        .fields()
        .iter()
        .map(|field| (field.name.clone(), field.transform))
        .collect::<Vec<_>>();
    assert_eq!(
        fields,
        [("mgm_bldrgst_pk_bucket".to_owned(), Transform::Bucket(32))]
    );
    Ok(())
}

#[test]
fn a_commit_reports_the_share_of_bytes_it_added_and_of_keys_it_changed() {
    use super::commit_line::write_shares;

    let summary = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    };
    let shares = |pairs: &[(&str, &str)]| write_shares(&summary(pairs)).collect::<Vec<_>>();
    // 2026-10-26: 48,477 of 39,861,511 keys changed and the whole table was written again.
    assert_eq!(
        shares(&[
            ("added-files-size", "4000"),
            ("total-files-size", "4000"),
            ("total-records", "39861511"),
            (super::KEYS_CHANGED_PROPERTY, "48477"),
        ]),
        vec![
            ("added_bytes_share".to_owned(), serde_json::json!(1.0)),
            (
                "keys_changed_share".to_owned(),
                serde_json::json!(48_477.0 / 39_861_511.0)
            ),
        ]
    );
    // No keys recorded: only the byte share; Iceberg leaves out an added size of zero.
    assert_eq!(
        shares(&[("total-files-size", "10"), ("total-records", "5")]),
        vec![("added_bytes_share".to_owned(), serde_json::json!(0.0))]
    );
    assert!(shares(&[("total-records", "5")]).is_empty());
}

#[test]
fn a_commit_reports_the_rows_its_table_holds() {
    use super::commit_line::current_records;
    use lakehouse_infrastructure::iceberg_rest_catalog::CURRENT_RECORDS_KEY;

    let summary = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    };
    assert_eq!(
        current_records(&summary(&[
            ("total-records", "107"),
            ("added-records", "7")
        ])),
        Some(107)
    );
    assert_eq!(
        current_records(&summary(&[
            ("total-records", "39932094"),
            ("total-position-deletes", "70583")
        ])),
        Some(39_861_511)
    );
    assert_eq!(
        current_records(&summary(&[
            ("total-records", "120"),
            (CURRENT_RECORDS_KEY, "100")
        ])),
        Some(100)
    );
    assert_eq!(current_records(&summary(&[("added-records", "7")])), None);
}
