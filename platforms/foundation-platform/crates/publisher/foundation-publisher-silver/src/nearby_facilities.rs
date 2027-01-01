//! The tables the facilities' file is read from, beside the rules the data API answers by
//! (`foundation_serving_files::nearby_facilities`).

pub use foundation_serving_files::nearby_facilities::*;

/// The 상가(상권) stores.
pub const STORE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_COMMERCIAL_DISTRICT.table_name;
/// The 대학, placed on the parcel their address resolved to: the file gives no point.
pub const UNIVERSITY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_UNIVERSITY.table_name;
/// The 고속도로 출입시설, placed by the 법정동 code their names resolved to.
pub const HIGHWAY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_HIGHWAY_ACCESS_POINT.table_name;

#[cfg(test)]
mod tests {
    use anyhow::Context;
    use serde_json::Value;

    use super::*;

    #[test]
    fn the_headers_are_the_file_contract_s() -> anyhow::Result<()> {
        let contract: Value = serde_json::from_str(include_str!(
            "../../../../datasets/sources/data-go-kr-file-data/data-go-kr-file-data.contract.json"
        ))?;
        let header = |table: &str| -> anyhow::Result<std::collections::BTreeSet<String>> {
            let file = &contract["files"][table.trim_start_matches("silver.")];
            let header = file
                .get("header")
                .or_else(|| file["member"].get("header"))
                .and_then(Value::as_array)
                .with_context(|| format!("no header for {table}"))?;
            Ok(header
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect())
        };
        for file in &POINT_FILES {
            let held = header(file.table)?;
            for name in [file.latitude, file.longitude]
                .into_iter()
                .chain(file.fields.iter().map(|(_, header)| *header))
            {
                assert!(held.contains(name), "{}: {name}", file.table);
            }
        }
        let university = header(UNIVERSITY_SOURCE.as_str())?;
        assert!(UNIVERSITY
            .1
            .iter()
            .all(|(_, name)| university.contains(*name)));
        let stores = header(STORE_SOURCE.as_str())?;
        assert!(stores.contains(STORE_COORDINATES.0) && stores.contains(STORE_COORDINATES.1));
        let highway = header(HIGHWAY_SOURCE.as_str())?;
        assert!(HIGHWAY_FIELDS
            .iter()
            .all(|(_, name)| highway.contains(*name)));
        Ok(())
    }
}
