//! `TB_IRSTT_BASS_HIST.xlsx` decoding for the industrial-complex profile Bronze object.
//!
//! Columns are located by header name, never by position, so a provider that inserts a column does
//! not silently shift every field by one.
//!
//! Every cell this decoder reads also goes through
//! [`foundation_shared_kernel::provider_text::decode_provider_html_text`]. The provider writes
//! HTML-escaped text into these cells — `전자부품&middot;컴퓨터` — and nothing downstream unescapes
//! it, so before this the escape reached the canonical table and the screen. Unescaping here rather
//! than per column is deliberate: a column added to the contract next month inherits it instead of
//! being the next one somebody forgets. The Bronze object itself is untouched; it stays the bytes
//! the provider sent.

use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Seek},
};

use anyhow::{bail, Context as _};
use calamine::{open_workbook_from_rs, Data, Reader, Xlsx};
use foundation_shared_kernel::provider_text::{decode_provider_html_text, entity_references};
use lakehouse_application::IndustrialComplexBronzeSourceRecord;
use zip::ZipArchive;

const HEADER_SNAPSHOT_PERIOD: &str = "sta_ym";
const HEADER_COMPLEX_CODE: &str = "krihs_irstt_code";
const HEADER_COMPLEX_NAME: &str = "krihs_irstt_nm";
const HEADER_COMPLEX_KIND: &str = "lrstt_ty";
const HEADER_STATUS: &str = "make_sttus_nm";
const HEADER_MANAGEMENT_AGENCY: &str = "manage_instt_nm";
/// The provider spells the developing-operator column `bsms_`; the typo is theirs and is load
/// bearing, so it is matched verbatim.
const HEADER_DEVELOPER: &str = "bsms_opertn_entrps_nm";
const HEADER_DESIGNATED_DATE: &str = "appn_de";
const HEADER_COMPLETION_DATE: &str = "compet_cnfm_de";
const HEADER_AREA: &str = "appn_ar";
const HEADER_CONSTRUCTION_START_DATE: &str = "strwrk_de";
const HEADER_DEVELOPMENT_PROGRESS: &str = "make_procs_rt";
const HEADER_LOT_SALES_STATUS: &str = "lttot_sttus_nm";
const HEADER_BUSINESS_PERIOD: &str = "bsms_pd";
const HEADER_DESIGNATION_BASIS_LAW: &str = "appn_basis_law";
const HEADER_DEVELOPMENT_METHOD: &str = "devlop_mth";
const HEADER_DEVELOPMENT_PURPOSE: &str = "make_purps_cn";
const HEADER_INVITED_INDUSTRIES: &str = "invite_upj";

// The worksheet has twenty header columns and this decoder reads eighteen of them. The two it
// leaves alone are left alone on measured evidence, recorded here because the next reader will
// otherwise see two unread columns and assume they were forgotten.
//
// `frst_regist_de` carries the Excel serial `45809` in all 1,442 rows — `1899-12-30 + 45809 days`
// is `2025-06-01`, which is the first day of the snapshot month `sta_ym=202506`. It is the date the
// provider's system wrote these rows, not the date any complex was first registered. Reading it
// into a column named for the latter would attach the same fabricated fact to all 1,442 complexes.
//
// `rent_hsmp_se_code` is blank in all 1,442 rows. A column no snapshot fills is a column with no
// producer, a shape this code refuses.

/// Headers a row cannot be decoded without.
///
/// Identity, classification, lineage — everything the row's shape depends on. A worksheet missing
/// one of these does not describe industrial complexes this pipeline can represent, so the decode
/// fails naming what is gone.
const REQUIRED_HEADERS: &[&str] = &[
    HEADER_SNAPSHOT_PERIOD,
    HEADER_COMPLEX_CODE,
    HEADER_COMPLEX_NAME,
    HEADER_COMPLEX_KIND,
    HEADER_STATUS,
    HEADER_MANAGEMENT_AGENCY,
    HEADER_DEVELOPER,
    HEADER_DESIGNATED_DATE,
    HEADER_COMPLETION_DATE,
    HEADER_AREA,
];

/// Headers this decoder reads but does not require.
///
/// The 202506 workbook has all eight. Requiring them would mean a provider that drops one column
/// next month keeps all 1,442 complexes out of the lakehouse, and this provider does empty columns:
/// `rent_hsmp_se_code` is a header it publishes with nothing under it in every row.
///
/// Not requiring them cannot mean not noticing them. A header that disappears would otherwise show
/// up as a column of nulls — a shape indistinguishable from a provider that stopped filling the
/// cells, and one nobody would investigate. [`DecodedProfileSheet::absent_optional_headers`] names
/// every one that was missing so the export summary reports the absence as an absence.
const OPTIONAL_HEADERS: &[&str] = &[
    HEADER_CONSTRUCTION_START_DATE,
    HEADER_DEVELOPMENT_PROGRESS,
    HEADER_LOT_SALES_STATUS,
    HEADER_BUSINESS_PERIOD,
    HEADER_DESIGNATION_BASIS_LAW,
    HEADER_DEVELOPMENT_METHOD,
    HEADER_DEVELOPMENT_PURPOSE,
    HEADER_INVITED_INDUSTRIES,
];

/// One decoded worksheet: its rows, what the header row did not have, and what the unescaping
/// could not resolve.
#[derive(Debug)]
pub struct DecodedProfileSheet {
    /// Decoded source records in sheet order.
    pub records: Vec<IndustrialComplexBronzeSourceRecord>,
    /// [`OPTIONAL_HEADERS`] the worksheet did not carry, in contract order.
    pub absent_optional_headers: Vec<&'static str>,
    /// Entity-shaped tokens still present after one unescaping pass, and how many cells carry each.
    ///
    /// Two things land here and both are worth seeing. A reference outside the shared table is one
    /// nobody has decided the meaning of. A reference the provider escaped twice — `&amp;ldquo;`
    /// occurs four times in the `202506` snapshot — decodes once to `&ldquo;` and stops there,
    /// because decoding a decode's output is what turns `&amp;lt;` into `<`. Neither is dropped and
    /// neither is guessed at; the export summary carries this map so the operator sees them.
    pub residual_entity_references: BTreeMap<String, u64>,
}

/// Reads the profile out of the zip Bronze holds, which holds one workbook.
///
/// # Errors
/// It is no such zip, or the workbook does not decode.
pub fn read_profile(
    zip: impl Read + Seek,
    sheet_name: Option<&str>,
    max_rows: Option<usize>,
) -> anyhow::Result<DecodedProfileSheet> {
    let mut archive = ZipArchive::new(zip).context("the profile is no zip")?;
    let mut workbooks = Vec::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index_raw(index)
            .with_context(|| format!("failed to inspect zip entry {index}"))?;
        let name = entry
            .name()
            .with_context(|| format!("failed to decode the name of zip entry {index}"))?;
        if !entry.is_dir() && name.to_ascii_lowercase().ends_with(".xlsx") {
            workbooks.push(index);
        }
    }
    let [workbook] = workbooks.as_slice() else {
        bail!(
            "the profile's zip must contain one .xlsx entry, found {}",
            workbooks.len()
        );
    };
    let mut bytes = Vec::new();
    archive
        .by_index(*workbook)
        .with_context(|| format!("failed to open zip entry {workbook}"))?
        .read_to_end(&mut bytes)
        .context("failed to read the workbook out of the profile's zip")?;
    decode_profile_rows(bytes, sheet_name, max_rows)
}

/// Decodes the profile worksheet into source records.
fn decode_profile_rows(
    workbook_bytes: Vec<u8>,
    sheet_name: Option<&str>,
    max_rows: Option<usize>,
) -> anyhow::Result<DecodedProfileSheet> {
    let mut workbook: Xlsx<_> = open_workbook_from_rs(Cursor::new(workbook_bytes))
        .context("failed to open the industrial-complex profile workbook")?;
    let sheet_name = select_sheet(&workbook, sheet_name)?;
    let range = workbook
        .worksheet_range(sheet_name.as_str())
        .with_context(|| format!("failed to read worksheet {sheet_name}"))?;

    let mut rows = range.rows();
    let header_row = rows
        .next()
        .context("the profile worksheet has no header row")?;
    let headers = header_index(header_row)?;

    let mut records = Vec::new();
    let mut residual_entity_references = BTreeMap::new();
    for (offset, row) in rows.enumerate() {
        if matches!(max_rows, Some(limit) if records.len() >= limit) {
            break;
        }
        if row.iter().all(|cell| cell_text(cell).is_none()) {
            continue;
        }
        tally_residual_entity_references(row, &headers, &mut residual_entity_references);
        // Row 1 is the header, so the first data row is row 2.
        let source_row_number = u64::try_from(offset + 2).context("row number exceeded u64")?;
        records.push(IndustrialComplexBronzeSourceRecord {
            official_complex_code: required_cell(
                row,
                &headers,
                HEADER_COMPLEX_CODE,
                source_row_number,
            )?,
            complex_name: required_cell(row, &headers, HEADER_COMPLEX_NAME, source_row_number)?,
            complex_kind_label: required_cell(
                row,
                &headers,
                HEADER_COMPLEX_KIND,
                source_row_number,
            )?,
            status_label: required_cell(row, &headers, HEADER_STATUS, source_row_number)?,
            management_agency_name: optional_cell(row, &headers, HEADER_MANAGEMENT_AGENCY),
            developer_name: optional_cell(row, &headers, HEADER_DEVELOPER),
            designated_date_raw: optional_cell(row, &headers, HEADER_DESIGNATED_DATE),
            completion_date_raw: optional_cell(row, &headers, HEADER_COMPLETION_DATE),
            official_area_sqm_raw: optional_cell(row, &headers, HEADER_AREA),
            construction_start_date_raw: optional_cell(
                row,
                &headers,
                HEADER_CONSTRUCTION_START_DATE,
            ),
            development_progress_percent_raw: optional_cell(
                row,
                &headers,
                HEADER_DEVELOPMENT_PROGRESS,
            ),
            lot_sales_status_label: optional_cell(row, &headers, HEADER_LOT_SALES_STATUS),
            business_period_raw: optional_cell(row, &headers, HEADER_BUSINESS_PERIOD),
            designation_basis_law_raw: optional_cell(row, &headers, HEADER_DESIGNATION_BASIS_LAW),
            development_method_raw: optional_cell(row, &headers, HEADER_DEVELOPMENT_METHOD),
            development_purpose_raw: optional_cell(row, &headers, HEADER_DEVELOPMENT_PURPOSE),
            invited_industries_raw: optional_cell(row, &headers, HEADER_INVITED_INDUSTRIES),
            snapshot_period: required_cell(
                row,
                &headers,
                HEADER_SNAPSHOT_PERIOD,
                source_row_number,
            )?,
            source_row_number,
        });
    }
    if records.is_empty() {
        bail!("the profile worksheet {sheet_name} has no data rows");
    }
    Ok(DecodedProfileSheet {
        records,
        absent_optional_headers: OPTIONAL_HEADERS
            .iter()
            .filter(|header| !headers.contains_key(**header))
            .copied()
            .collect(),
        residual_entity_references,
    })
}

/// Counts what one unescaped row still carries that is shaped like an entity reference.
///
/// Walks the two header contracts rather than a third list of text columns: a column added to
/// [`REQUIRED_HEADERS`] or [`OPTIONAL_HEADERS`] is reported without anyone remembering to add it
/// here, and the two provider columns this decoder deliberately does not read stay unreported
/// because they are not in either list.
fn tally_residual_entity_references(
    row: &[Data],
    headers: &BTreeMap<String, usize>,
    into: &mut BTreeMap<String, u64>,
) {
    for header in REQUIRED_HEADERS.iter().chain(OPTIONAL_HEADERS) {
        let Some(value) = optional_cell(row, headers, header) else {
            continue;
        };
        for reference in entity_references(value.as_str()) {
            *into.entry(reference).or_default() += 1;
        }
    }
}

fn select_sheet<RS>(workbook: &Xlsx<RS>, pinned: Option<&str>) -> anyhow::Result<String>
where
    RS: std::io::Read + std::io::Seek,
{
    let names = workbook.sheet_names();
    if let Some(pinned) = pinned {
        if !names.iter().any(|name| name == pinned) {
            bail!("pinned worksheet {pinned} not found; workbook holds {names:?}");
        }
        return Ok(pinned.to_owned());
    }
    match names.as_slice() {
        [only] => Ok(only.clone()),
        [] => bail!("the profile workbook holds no worksheet"),
        _ => bail!(
            "the profile workbook holds {} worksheets {names:?}; pin the exact worksheet",
            names.len()
        ),
    }
}

fn header_index(header_row: &[Data]) -> anyhow::Result<BTreeMap<String, usize>> {
    let mut headers = BTreeMap::new();
    for (index, cell) in header_row.iter().enumerate() {
        if let Some(name) = cell_text(cell) {
            headers.entry(name.to_lowercase()).or_insert(index);
        }
    }
    let missing = REQUIRED_HEADERS
        .iter()
        .filter(|header| !headers.contains_key(**header))
        .copied()
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        let found = headers.keys().cloned().collect::<Vec<_>>();
        bail!("the profile worksheet is missing columns {missing:?}; it holds {found:?}");
    }
    Ok(headers)
}

fn required_cell(
    row: &[Data],
    headers: &BTreeMap<String, usize>,
    header: &str,
    source_row_number: u64,
) -> anyhow::Result<String> {
    optional_cell(row, headers, header)
        .with_context(|| format!("row {source_row_number}: required column {header} is blank"))
}

/// Reads one cell as unescaped text, treating a blank cell as absent.
///
/// The unescaping happens here, at the single point where a provider cell becomes a Rust `String`,
/// so every column the contracts name inherits it. The trim runs again afterwards because a
/// reference can decode to whitespace — `&nbsp;` names U+00A0 — and a cell holding only that says
/// nothing, exactly like a cell holding only spaces.
fn optional_cell(row: &[Data], headers: &BTreeMap<String, usize>, header: &str) -> Option<String> {
    headers
        .get(header)
        .and_then(|index| row.get(*index))
        .and_then(cell_text)
        .map(|text| decode_provider_html_text(text.as_str()).trim().to_owned())
        .filter(|text| !text.is_empty())
}

/// Renders one cell as trimmed text, treating a blank cell as absent.
fn cell_text(cell: &Data) -> Option<String> {
    let text = match cell {
        Data::Empty => return None,
        Data::String(value) => value.trim().to_owned(),
        Data::Int(value) => value.to_string(),
        Data::Float(value) => format_float(*value),
        Data::Bool(value) => value.to_string(),
        Data::DateTime(value) => value.as_datetime().map_or_else(
            || format_float(value.as_f64()),
            |value| value.format("%Y%m%d").to_string(),
        ),
        Data::DateTimeIso(value) | Data::DurationIso(value) => value.trim().to_owned(),
        Data::Error(_) => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// Renders a numeric cell without the trailing `.0` an integral f64 would otherwise carry, which
/// would turn `19640415` into `19640415.0` and fail date validation.
fn format_float(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{value:.0}");
    }
    value.to_string()
}

#[cfg(any(test, feature = "test-fixtures"))]
pub mod tests_support {
    use std::io::Write as _;

    use zip::{write::SimpleFileOptions, ZipWriter};

    /// Builds a minimal single-sheet xlsx whose first row is the header row.
    ///
    /// Cells that parse as a number are written as numeric cells and everything else as an inline
    /// string, so the decoder is exercised against both `Data::Float` and `Data::String`.
    pub fn build_profile_workbook(rows: &[&[&str]]) -> anyhow::Result<Vec<u8>> {
        let mut sheet = String::from(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for (row_index, row) in rows.iter().enumerate() {
            sheet.push_str(&format!(r#"<row r="{}">"#, row_index + 1));
            for (column_index, value) in row.iter().enumerate() {
                let reference = format!("{}{}", column_name(column_index), row_index + 1);
                if value.is_empty() {
                    continue;
                }
                if row_index > 0 && value.parse::<f64>().is_ok() {
                    sheet.push_str(&format!(r#"<c r="{reference}"><v>{value}</v></c>"#));
                } else {
                    sheet.push_str(&format!(
                        r#"<c r="{reference}" t="inlineStr"><is><t>{}</t></is></c>"#,
                        escape_xml(value)
                    ));
                }
            }
            sheet.push_str("</row>");
        }
        sheet.push_str("</sheetData></worksheet>");

        let mut buffer = Vec::new();
        {
            let cursor = std::io::Cursor::new(&mut buffer);
            let mut writer = ZipWriter::new(cursor);
            let options = SimpleFileOptions::default();
            for (name, body) in [
                ("[Content_Types].xml", CONTENT_TYPES),
                ("_rels/.rels", ROOT_RELS),
                ("xl/workbook.xml", WORKBOOK),
                ("xl/_rels/workbook.xml.rels", WORKBOOK_RELS),
            ] {
                writer.start_file(name, options)?;
                writer.write_all(body.as_bytes())?;
            }
            writer.start_file("xl/worksheets/sheet1.xml", options)?;
            writer.write_all(sheet.as_bytes())?;
            writer.finish()?;
        }
        Ok(buffer)
    }

    fn column_name(index: usize) -> String {
        let mut index = index;
        let mut name = String::new();
        loop {
            name.insert(0, char::from(b'A' + u8::try_from(index % 26).unwrap_or(0)));
            if index < 26 {
                return name;
            }
            index = index / 26 - 1;
        }
    }

    fn escape_xml(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }

    const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#;

    const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

    const WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="TB_IRSTT_BASS_HIST" sheetId="1" r:id="rId1"/></sheets></workbook>"#;

    const WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
}

#[cfg(test)]
mod tests {
    use super::{
        decode_profile_rows, tests_support::build_profile_workbook, OPTIONAL_HEADERS,
        REQUIRED_HEADERS,
    };

    /// The eighteen headers this decoder reads, in the order the fixture rows below use.
    fn header() -> &'static [&'static str] {
        &[
            "sta_ym",
            "krihs_irstt_code",
            "krihs_irstt_nm",
            "lrstt_ty",
            "make_sttus_nm",
            "manage_instt_nm",
            "bsms_opertn_entrps_nm",
            "appn_de",
            "compet_cnfm_de",
            "appn_ar",
            "strwrk_de",
            "make_procs_rt",
            "lttot_sttus_nm",
            "bsms_pd",
            "appn_basis_law",
            "devlop_mth",
            "make_purps_cn",
            "invite_upj",
        ]
    }

    fn full_row() -> &'static [&'static str] {
        &[
            "202506",
            "111010",
            "구로디지털단지",
            "국가",
            "조성완료",
            "한국산업단지공단",
            "",
            "19640415",
            "",
            "1925368.7",
            "19650312",
            "100",
            "분양완료",
            "1964-04~1974-11",
            "산업입지 및 개발에 관한 법률",
            "공영개발",
            "수출산업 육성",
            "전자부품",
        ]
    }

    #[test]
    fn decodes_numeric_cells_without_a_trailing_decimal_point() -> anyhow::Result<()> {
        let workbook = build_profile_workbook(&[header(), full_row()])?;

        let sheet = decode_profile_rows(workbook, None, None)?;
        let records = sheet.records;

        assert_eq!(records.len(), 1);
        assert_eq!(records[0].snapshot_period, "202506");
        assert_eq!(records[0].official_complex_code, "111010");
        assert_eq!(records[0].complex_name, "구로디지털단지");
        assert_eq!(records[0].designated_date_raw.as_deref(), Some("19640415"));
        assert_eq!(records[0].completion_date_raw, None);
        assert_eq!(records[0].developer_name, None);
        assert_eq!(
            records[0].official_area_sqm_raw.as_deref(),
            Some("1925368.7")
        );
        assert_eq!(records[0].source_row_number, 2);
        assert!(sheet.absent_optional_headers.is_empty());
        Ok(())
    }

    #[test]
    fn reads_every_column_the_eight_new_contract_columns_come_from() -> anyhow::Result<()> {
        let sheet =
            decode_profile_rows(build_profile_workbook(&[header(), full_row()])?, None, None)?;
        let record = &sheet.records[0];

        assert_eq!(
            record.construction_start_date_raw.as_deref(),
            Some("19650312")
        );
        // `100` is written as a numeric cell by the fixture builder, so this also pins that a whole
        // number does not come back as `100.0`.
        assert_eq!(
            record.development_progress_percent_raw.as_deref(),
            Some("100")
        );
        assert_eq!(record.lot_sales_status_label.as_deref(), Some("분양완료"));
        assert_eq!(
            record.business_period_raw.as_deref(),
            Some("1964-04~1974-11")
        );
        assert_eq!(
            record.designation_basis_law_raw.as_deref(),
            Some("산업입지 및 개발에 관한 법률")
        );
        assert_eq!(record.development_method_raw.as_deref(), Some("공영개발"));
        assert_eq!(
            record.development_purpose_raw.as_deref(),
            Some("수출산업 육성")
        );
        assert_eq!(record.invited_industries_raw.as_deref(), Some("전자부품"));
        Ok(())
    }

    /// A dropped optional header does not stop the decode, and it does not pass unremarked either.
    /// Silence here would be a column of nulls that reads exactly like a provider who stopped
    /// filling the cells.
    #[test]
    fn a_missing_optional_header_is_named_rather_than_decoded_as_null() -> anyhow::Result<()> {
        let mut headers = header().to_vec();
        let mut values = full_row().to_vec();
        let dropped = headers
            .iter()
            .position(|name| *name == "bsms_pd")
            .expect("the fixture header carries bsms_pd");
        headers.remove(dropped);
        values.remove(dropped);

        let sheet = decode_profile_rows(build_profile_workbook(&[&headers, &values])?, None, None)?;

        assert_eq!(sheet.records.len(), 1);
        assert_eq!(sheet.records[0].business_period_raw, None);
        assert_eq!(sheet.absent_optional_headers, vec!["bsms_pd"]);
        // The rest of the row is unaffected: one absent column is not a reason to lose 1,442 rows.
        assert_eq!(sheet.records[0].official_complex_code, "111010");
        assert_eq!(
            sheet.records[0].lot_sales_status_label.as_deref(),
            Some("분양완료")
        );
        Ok(())
    }

    #[test]
    fn columns_are_located_by_header_name_not_position() -> anyhow::Result<()> {
        let mut shuffled = header().to_vec();
        shuffled.reverse();
        shuffled.insert(0, "unrelated_new_provider_column");
        let mut values = full_row().to_vec();
        values.reverse();
        values.insert(0, "noise");

        let sheet =
            decode_profile_rows(build_profile_workbook(&[&shuffled, &values])?, None, None)?;
        let records = sheet.records;

        assert_eq!(records[0].official_complex_code, "111010");
        assert_eq!(records[0].snapshot_period, "202506");
        assert_eq!(
            records[0].official_area_sqm_raw.as_deref(),
            Some("1925368.7")
        );
        // The eight columns this change added are located the same way, so an inserted provider
        // column shifts none of them either.
        assert_eq!(
            records[0].lot_sales_status_label.as_deref(),
            Some("분양완료")
        );
        assert_eq!(
            records[0].construction_start_date_raw.as_deref(),
            Some("19650312")
        );
        assert_eq!(
            records[0].invited_industries_raw.as_deref(),
            Some("전자부품")
        );
        assert!(sheet.absent_optional_headers.is_empty());
        Ok(())
    }

    #[test]
    fn a_missing_provider_column_names_what_is_missing() -> anyhow::Result<()> {
        let mut incomplete = header().to_vec();
        incomplete.retain(|name| *name != "appn_ar");

        let error = decode_profile_rows(
            build_profile_workbook(&[&incomplete, &["202506"]])?,
            None,
            None,
        )
        .expect_err("a missing column must fail");

        assert!(format!("{error:#}").contains("appn_ar"), "{error:#}");
        Ok(())
    }

    #[test]
    fn a_blank_required_cell_fails_with_its_row_number() -> anyhow::Result<()> {
        let error = decode_profile_rows(
            build_profile_workbook(&[
                header(),
                &["202506", "", "구로", "국가", "조성완료", "", "", "", "", ""],
            ])?,
            None,
            None,
        )
        .expect_err("a blank identity cell must fail");

        assert!(format!("{error:#}").contains("row 2"), "{error:#}");
        Ok(())
    }

    #[test]
    fn max_rows_bounds_a_smoke_decode() -> anyhow::Result<()> {
        let row_a = &[
            "202506",
            "111010",
            "가",
            "국가",
            "조성완료",
            "",
            "",
            "",
            "",
            "1",
        ];
        let row_b = &[
            "202506",
            "111020",
            "나",
            "국가",
            "조성완료",
            "",
            "",
            "",
            "",
            "2",
        ];
        let sheet = decode_profile_rows(
            build_profile_workbook(&[header(), row_a, row_b])?,
            None,
            Some(1),
        )?;

        assert_eq!(sheet.records.len(), 1);
        assert_eq!(sheet.records[0].official_complex_code, "111010");
        Ok(())
    }

    /// The escape the provider writes into free-text cells, on the column that carries 437 of the
    /// 580 escaped canonical rows. Before this the interpunct reached the screen as `&middot;`.
    #[test]
    fn provider_escapes_are_unescaped_out_of_the_cell() -> anyhow::Result<()> {
        let mut values = full_row().to_vec();
        let invited = column_of("invite_upj");
        let purpose = column_of("make_purps_cn");
        let name = column_of("krihs_irstt_nm");
        values[invited] = "전자부품&middot;컴퓨터&middot;영상&middot;음향및통신장비제조업";
        values[purpose] = "R&amp;D 및 &ldquo;신기술산업&rdquo;, &#39;인큐베이터&#39;";
        values[name] = "구미국가산업단지(제2&middot;3&middot;4&middot;확장단지)";

        let sheet = decode_profile_rows(build_profile_workbook(&[header(), &values])?, None, None)?;
        let record = &sheet.records[0];

        assert_eq!(
            record.invited_industries_raw.as_deref(),
            Some("전자부품·컴퓨터·영상·음향및통신장비제조업")
        );
        assert_eq!(
            record.development_purpose_raw.as_deref(),
            Some("R&D 및 “신기술산업”, '인큐베이터'")
        );
        assert_eq!(record.complex_name, "구미국가산업단지(제2·3·4·확장단지)");
        assert!(sheet.residual_entity_references.is_empty());
        Ok(())
    }

    /// One pass, and the row that proves the boundary. `&amp;lt;` must reach the lakehouse as
    /// `&lt;`; a second pass would make it `<`, which is a tag the source never wrote.
    #[test]
    fn an_escaped_ampersand_is_unescaped_exactly_once_and_the_remainder_is_reported(
    ) -> anyhow::Result<()> {
        let mut values = full_row().to_vec();
        values[column_of("make_purps_cn")] = "&amp;lt;태그&amp;gt;";
        // Row 244710 of the measured snapshot: the provider escaped these references twice.
        values[column_of("invite_upj")] = "&amp;ldquo;지역전략산업&amp;rdquo;";

        let sheet = decode_profile_rows(build_profile_workbook(&[header(), &values])?, None, None)?;
        let record = &sheet.records[0];

        assert_eq!(
            record.development_purpose_raw.as_deref(),
            Some("&lt;태그&gt;"),
            "a second unescaping pass would have produced a tag the source never wrote"
        );
        assert_eq!(
            record.invited_industries_raw.as_deref(),
            Some("&ldquo;지역전략산업&rdquo;")
        );
        assert_eq!(
            sheet.residual_entity_references,
            [
                ("&gt;".to_owned(), 1),
                ("&ldquo;".to_owned(), 1),
                ("&lt;".to_owned(), 1),
                ("&rdquo;".to_owned(), 1),
            ]
            .into_iter()
            .collect(),
            "what one pass could not resolve is reported, not dropped and not decoded again"
        );
        Ok(())
    }

    /// A reference nobody has decided the meaning of survives the cell and is named.
    #[test]
    fn an_undecided_reference_is_neither_dropped_nor_guessed_at() -> anyhow::Result<()> {
        let mut values = full_row().to_vec();
        values[column_of("make_purps_cn")] = "수출산업&hellip;육성";

        let sheet = decode_profile_rows(build_profile_workbook(&[header(), &values])?, None, None)?;

        assert_eq!(
            sheet.records[0].development_purpose_raw.as_deref(),
            Some("수출산업&hellip;육성")
        );
        assert_eq!(
            sheet.residual_entity_references,
            [("&hellip;".to_owned(), 1)].into_iter().collect()
        );
        Ok(())
    }

    /// A cell whose only content is a reference to whitespace states nothing, and says so.
    #[test]
    fn a_cell_holding_only_a_whitespace_reference_is_absent() -> anyhow::Result<()> {
        let mut values = full_row().to_vec();
        values[column_of("make_purps_cn")] = "&nbsp;";

        let sheet = decode_profile_rows(build_profile_workbook(&[header(), &values])?, None, None)?;

        assert_eq!(sheet.records[0].development_purpose_raw, None);
        Ok(())
    }

    fn column_of(header_name: &str) -> usize {
        header()
            .iter()
            .position(|name| *name == header_name)
            .expect("the fixture header carries every column this decoder reads")
    }

    /// The two provider columns this decoder deliberately does not read. Naming them in a test is
    /// what stops a later reader from "fixing" the omission, and this
    /// fails if either header quietly acquires a constant here.
    #[test]
    fn the_two_excluded_provider_columns_stay_unread() {
        for excluded in ["frst_regist_de", "rent_hsmp_se_code"] {
            assert!(
                !REQUIRED_HEADERS.contains(&excluded) && !OPTIONAL_HEADERS.contains(&excluded),
                "{excluded} is read despite root ADR-0044"
            );
        }
    }
}
