//! Shared bounded HUB register handoff engine (root ADR-0092/0094).

#[cfg(test)]
mod annex_parking_tests;
#[cfg(test)]
mod apartment_price_tests;
#[cfg(test)]
mod building_outline_tests;
#[cfg(test)]
mod demolition_loss_tests;
#[cfg(test)]
mod energy_monthly_tests;
#[cfg(test)]
mod exclusive_unit_tests;
#[cfg(test)]
mod family_tests;
#[cfg(test)]
mod floor_overview_tests;
#[cfg(test)]
mod housing_permit_basis_tests;
mod layout;
#[cfg(test)]
mod maintenance_regular_inspection_tests;
#[cfg(test)]
mod major_repair_tests;
#[cfg(test)]
mod permit_parking_tests;
#[cfg(test)]
mod site_location_tests;
#[cfg(test)]
mod structure_ledger_tests;
#[cfg(test)]
mod sub_parcel_tests;
#[cfg(test)]
mod temporary_building_tests;
#[cfg(test)]
mod test_support;
mod zip_stream;

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Seek},
    path::PathBuf,
};

use anyhow::{ensure, Context};
use chrono::Utc;
use flate2::Crc;
use foundation_outbox::{object_storage::WorkStoreSettings, R2ObjectStorage};
use foundation_shared_kernel::pnu::SigunguCrosswalk;
use serde::Serialize;
#[cfg(test)]
use serde_json::{json, Value};
#[cfg(test)]
use sha2::Digest;
#[cfg(test)]
use std::io::Write;
use uuid::Uuid;

use crate::{
    data_go_kr_file_data_stage::literal,
    duckdb_parquet_stage::{sql_path, DuckDbParquetStage},
    provider_csv::unicode_trim as trimmed,
    silver_handoff_io::{
        bronze_reader, open_sink, open_source, refuse_existing_outputs, HandoffSink, InputSource,
        OutputSink, PendingOutput, SeekableSource,
    },
};
use foundation_shared_kernel::settings::{self, setting};
pub use layout::Layout;

/// Every HUB handoff part is Parquet (W138).
const HANDOFF_SUFFIX: &str = ".parquet";

const GENERATED_COLUMNS: [&str; 8] = [
    "pnu",
    "raw_columns",
    "vintage",
    "source_record_id",
    "source_part_id",
    "source_line_number",
    "source_snapshot_id",
    "ingested_at_utc",
];

#[derive(Clone)]
struct Config {
    input_object_key: String,
    /// The provider month of the input, from its name (`Layout::vintage_of`).
    vintage: String,
    output_prefix: OutputSink,
    source_snapshot_id: String,
    summary_path: Option<PathBuf>,
}

impl Config {
    fn output(&self, suffix: &str) -> OutputSink {
        match &self.output_prefix {
            OutputSink::R2Object(prefix) => OutputSink::R2Object(format!("{prefix}/{suffix}")),
            OutputSink::LocalPath(prefix) => OutputSink::LocalPath(prefix.join(suffix)),
        }
    }

    fn prefix_name(&self) -> String {
        match &self.output_prefix {
            OutputSink::R2Object(prefix) => prefix.clone(),
            OutputSink::LocalPath(prefix) => prefix.to_string_lossy().into_owned(),
        }
    }

    fn object_stem(&self) -> anyhow::Result<&str> {
        self.input_object_key
            .rsplit('/')
            .next()
            .and_then(|s| s.strip_suffix(".zip"))
            .filter(|s| !s.is_empty())
            .context("input object must name a ZIP")
    }
}

fn output_name(output: &OutputSink) -> String {
    match output {
        OutputSink::R2Object(key) => key.clone(),
        OutputSink::LocalPath(path) => path.to_string_lossy().into_owned(),
    }
}

#[derive(Debug, Serialize)]
struct Part {
    object_key: String,
    rows: u64,
    bytes: u64,
}

/// The reason a HUB row is rejected: its line splits into another number of columns than the layout's.
const WRONG_COLUMN_COUNT: &str = "wrong_column_count";

#[derive(Debug, Serialize)]
struct Report {
    schema_version: u32,
    status: &'static str,
    input_object_key: String,
    source_snapshot_id: String,
    output_object_prefix: String,
    vintage: String,
    rows_per_part: u64,
    rows_read: u64,
    rows_emitted: u64,
    rejected_rows: u64,
    /// The rejected rows by reason, the key every export's summary gives them under (the release's
    /// row account reads it, `row_account_count::unkept_of_summary`).
    rejected_row_reasons: BTreeMap<String, u64>,
    /// Lines joined to the row before them because a value's line break cut it
    /// (`Layout::joins_broken_lines`); `rows_read` counts the joined row once.
    #[serde(skip_serializing_if = "is_zero")]
    joined_lines: u64,
    pnu_ok: u64,
    pnu_bad: u64,
    /// Rows each extra PNU column (`Layout::extra_pnus`) got a PNU for; the rest are null.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    extra_pnu_ok: BTreeMap<String, u64>,
    parts: Vec<Part>,
    /// Where the 시군구 crosswalk came from (root ADR-0143 §5); empty for a crosswalk built in code.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    sigungu_crosswalk: BTreeMap<String, String>,
}

impl Report {
    fn new(config: &Config, layout: &Layout) -> Self {
        Self {
            schema_version: 1,
            status: "complete",
            input_object_key: config.input_object_key.clone(),
            source_snapshot_id: config.source_snapshot_id.clone(),
            output_object_prefix: config.prefix_name(),
            vintage: config.vintage.clone(),
            rows_per_part: layout.rows_per_part,
            rows_read: 0,
            rows_emitted: 0,
            rejected_rows: 0,
            rejected_row_reasons: BTreeMap::new(),
            joined_lines: 0,
            pnu_ok: 0,
            pnu_bad: 0,
            extra_pnu_ok: layout
                .extra_pnus
                .keys()
                .map(|name| (name.clone(), 0))
                .collect(),
            parts: Vec::new(),
            sigungu_crosswalk: BTreeMap::new(),
        }
    }

    fn publish(
        self,
        config: &Config,
        open: &mut impl FnMut(&OutputSink) -> anyhow::Result<HandoffSink>,
    ) -> anyhow::Result<Self> {
        ensure!(
            self.rows_read == self.rows_emitted + self.rejected_rows
                && self.rows_emitted == self.pnu_ok + self.pnu_bad
                && self.rows_emitted == self.parts.iter().map(|part| part.rows).sum::<u64>(),
            "HUB handoff row accounting differs"
        );
        let manifest = config.output(&format!("{}/manifest.json", config.object_stem()?));
        let mut sink = open(&manifest)?;
        serde_json::to_writer(&mut sink, &self)?;
        sink.finish()?;
        if let Some(path) = &config.summary_path {
            let mut pending = PendingOutput::create(path)?;
            serde_json::to_writer_pretty(pending.file_mut()?, &self)?;
            pending.sync_and_commit(path)?;
        }
        Ok(self)
    }
}

// serde's `skip_serializing_if` passes the field by reference.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// Exports one national ZIP of the layout's source with bounded input/output memory.
///
/// Which ZIP is the caller's: `{env}_INPUT_OBJECT_KEY` with the size the Bronze ledger records
/// for it in `{env}_INPUT_OBJECT_BYTES`. The Silver refresh passes the newest complete release
/// (root ADR-0169); a manual run passes the ledger row it means.
///
/// # Errors
/// Fails on invalid configuration, changed source layout/integrity or publication errors.
pub async fn run(env: &str, layout: Layout) -> anyhow::Result<()> {
    let name = |suffix: &str| format!("{env}_{suffix}");
    let given = settings::load_args(
        [
            "INPUT_OBJECT_KEY",
            "INPUT_OBJECT_BYTES",
            "OUTPUT_OBJECT_PREFIX",
            "SOURCE_SNAPSHOT_ID",
            "SUMMARY_PATH",
        ]
        .map(|suffix| setting(&name(suffix))),
    )?;
    let key = given.required(&name("INPUT_OBJECT_KEY"))?;
    let vintage = layout.vintage_of(&key)?;
    let expected_bytes: u64 = given
        .required(&name("INPUT_OBJECT_BYTES"))?
        .parse()
        .with_context(|| format!("{env}_INPUT_OBJECT_BYTES must be the ledger's byte count"))?;
    ensure!(
        expected_bytes > 0,
        "{env}_INPUT_OBJECT_BYTES must be positive"
    );
    let prefix = given.required(&name("OUTPUT_OBJECT_PREFIX"))?;
    ensure!(
        prefix.starts_with("work/")
            && !prefix.ends_with('/')
            && !prefix.contains([',', '\n', '\r', '\t', '\\'])
            && prefix
                .split('/')
                .all(|part| !part.is_empty() && part != "." && part != ".."),
        "output prefix must be a canonical work/ key"
    );
    let config = Config {
        input_object_key: key.clone(),
        vintage,
        output_prefix: OutputSink::R2Object(prefix),
        source_snapshot_id: given.required(&name("SOURCE_SNAPSHOT_ID"))?,
        summary_path: given.optional(&name("SUMMARY_PATH")).map(PathBuf::from),
    };
    let manifest = config.output(&format!("{}/manifest.json", config.object_stem()?));
    refuse_existing_outputs(&manifest, config.summary_path.as_deref())?;
    // The parts and their manifest go to the work store (W140): the run that wrote them reads them
    // back, inside AWS.
    let storage = R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?;
    ensure!(
        !storage.object_exists(&output_name(&manifest)).await?,
        "completed handoff manifest already exists; use it for loading"
    );
    let source = open_source(&InputSource::R2Object(key), Some(&bronze_reader()?)).await?;
    if let SeekableSource::R2(reader) = &source {
        ensure!(
            reader.object_bytes() == expected_bytes,
            "R2 object size differs from the Bronze ledger's"
        );
    }
    let sigungu_crosswalk = crate::sigungu_crosswalk::hub_sigungu_crosswalk().await?;
    let layout_name = layout.inner_file.clone();
    let runtime = tokio::runtime::Handle::current();
    let report = tokio::task::spawn_blocking(move || {
        convert(source, &config, &layout, &sigungu_crosswalk, |output| {
            runtime.block_on(open_sink(output, Some(&storage)))
        })
    })
    .await
    .context("failed to join HUB register conversion")??;
    tracing::info!(
        rows_read = report.rows_read,
        rows_emitted = report.rows_emitted,
        rejected_rows = report.rejected_rows,
        pnu_ok = report.pnu_ok,
        pnu_bad = report.pnu_bad,
        parts = report.parts.len(),
        dataset = layout_name,
        "HUB register Silver handoff published"
    );
    Ok(())
}

/// The rows of one chunk, as the reader cut them from the ZIP member.
struct Chunk {
    /// The rows' bytes, without their line endings, one after another.
    bytes: Vec<u8>,
    /// Each row's source line number and where its bytes end in `bytes`.
    rows: Vec<(u64, usize)>,
}

/// Converts the member on `DuckDB` (W138): the reader frames each row (its line, a value's line
/// break joined, a wrong width refused, the member's CRC) and appends it as it is; one `SELECT`
/// a part maps its `rows_per_part` rows on every thread the engine has, into its Parquet part.
fn convert<R: Read + Seek>(
    source: R,
    config: &Config,
    layout: &Layout,
    sigungu_crosswalk: &SigunguCrosswalk,
    open: impl Fn(&OutputSink) -> anyhow::Result<HandoffSink>,
) -> anyhow::Result<Report> {
    layout.validate()?;
    let member = zip_stream::open(source, |name| layout.accepts_member(name))?;
    let mut report = Report::new(config, layout);
    report.sigungu_crosswalk = sigungu_crosswalk.provenance().clone();
    let attempt = format!("{}/run={}", config.object_stem()?, Uuid::new_v4());
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let connection = stage.connection();
    connection.execute_batch("CREATE TABLE staged (ordinal UBIGINT, line UBIGINT, row VARCHAR)")?;
    let mut chunks = ChunkReader::new(member.decoder, layout)?;
    {
        let mut appender = connection.appender("staged")?;
        let mut ordinal = 0_u64;
        while let Some(chunk) = chunks.next_chunk(layout, &mut report)? {
            let mut start = 0;
            for &(line, end) in &chunk.rows {
                let text = std::str::from_utf8(&chunk.bytes[start..end])
                    .context("HUB row is not UTF-8")?;
                start = end;
                ordinal += 1;
                appender.append_row(duckdb::params![ordinal, line, text])?;
            }
        }
        appender.flush()?;
    }
    let (decoder, crc) = chunks.finish();
    ensure!(
        decoder.total_in() == member.compressed_bytes
            && decoder.total_out() == member.uncompressed_bytes
            && crc == member.crc32,
        "HUB ZIP CRC/size integrity check failed"
    );
    let parts = stage.directory().join("parts");
    let part_key = output_name(&config.output(&format!("{attempt}/part-")));
    // One part at a time, by its ordinals (the staged table holds them in order, so each part's
    // scan skips the others' row groups): a single COPY … PARTITION_BY over every part held a
    // buffer per open part at once and spilled past its 28.6 GiB temp ceiling on the 공동주택가격
    // member (2026-12-16, five runs), never writing a part. The files are as that COPY left them:
    // `part=<n>/data_0.parquet` without the `part` column.
    let staged: u64 = connection.query_row("SELECT count(*) FROM staged", [], |row| row.get(0))?;
    for number in 1..=staged.div_ceil(layout.rows_per_part) {
        let first = (number - 1) * layout.rows_per_part + 1;
        let last = number * layout.rows_per_part;
        let dir = parts.join(format!("part={number}"));
        std::fs::create_dir_all(&dir)?;
        connection
            .execute_batch(&format!(
                "COPY (SELECT * EXCLUDE (part) FROM ({})) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
                mapping_select(layout, config, sigungu_crosswalk, &part_key, (first, last))?,
                sql_path(&dir.join("data_0.parquet"))?
            ))
            .with_context(|| format!("DuckDB could not map the HUB rows of part {number}"))?;
    }
    let extra: Vec<&String> = layout.extra_pnus.keys().collect();
    let counts = std::iter::once(if layout.parcel_link.is_some() {
        "0".to_owned()
    } else {
        "count(pnu)".to_owned()
    })
    .chain(extra.iter().map(|name| format!("count({name})")))
    .collect::<Vec<_>>()
    .join(", ");
    let mut statement = connection.prepare(&format!(
        "SELECT part, count(*), {counts} FROM read_parquet('{}/*/*.parquet', hive_partitioning = true) \
         GROUP BY part ORDER BY part",
        sql_path(&parts)?
    ))?;
    let tallies = statement
        .query_map([], |row| {
            let mut values = Vec::with_capacity(extra.len() + 3);
            for index in 0..extra.len() + 3 {
                values.push(row.get::<_, u64>(index)?);
            }
            Ok(values)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (index, tally) in tallies.iter().enumerate() {
        let number = tally[0];
        ensure!(
            usize::try_from(number)? == index + 1,
            "HUB export parts are not contiguous"
        );
        let output = config.output(&format!("{attempt}/part-{number:04}{HANDOFF_SUFFIX}"));
        let mut sink = open(&output)?;
        let file = parts.join(format!("part={number}")).join("data_0.parquet");
        std::io::copy(
            &mut std::fs::File::open(&file)
                .with_context(|| format!("the part file {} is missing", file.display()))?,
            &mut sink,
        )?;
        let bytes = sink.finish()?;
        report.rows_emitted += tally[1];
        report.pnu_ok += tally[2];
        report.pnu_bad += tally[1] - tally[2];
        for (name, ok) in extra.iter().zip(&tally[3..]) {
            *report.extra_pnu_ok.entry((*name).clone()).or_default() += ok;
        }
        report.parts.push(Part {
            object_key: output_name(&output),
            rows: tally[1],
            bytes,
        });
    }
    ensure!(
        report.rows_read > 0 && report.rows_emitted > 0,
        "HUB ZIP has no emitted rows"
    );
    report.publish(config, &mut |output| open(output))
}

/// Cuts the member's lines into chunks of `rows_per_part` well-formed rows, in order; counts every
/// line and the rejected ones, and the member's CRC.
struct ChunkReader<D> {
    reader: BufReader<D>,
    crc: Crc,
    line: Vec<u8>,
    /// Physical lines read: a row's line number is its first line's.
    lines_read: u64,
    rows_per_part: usize,
}

impl<D: Read> ChunkReader<D> {
    fn new(decoder: D, layout: &Layout) -> anyhow::Result<Self> {
        Ok(Self {
            reader: BufReader::with_capacity(64 * 1024, decoder),
            crc: Crc::new(),
            line: Vec::new(),
            lines_read: 0,
            rows_per_part: usize::try_from(layout.rows_per_part)?,
        })
    }

    /// The next chunk, or `None` after the member's last row. A full chunk is shrunk to its length
    /// before it is handed on, so a queued chunk holds its rows and not the `Vec`'s spare growth.
    fn next_chunk(
        &mut self,
        layout: &Layout,
        report: &mut Report,
    ) -> anyhow::Result<Option<Chunk>> {
        let mut chunk = Chunk {
            bytes: Vec::new(),
            rows: Vec::new(),
        };
        let mut line = std::mem::take(&mut self.line);
        let mut next = Vec::new();
        while chunk.rows.len() < self.rows_per_part {
            line.clear();
            if !self.read_line(&mut line, layout)? {
                break;
            }
            let first_line = self.lines_read;
            report.rows_read += 1;
            let mut width = line.split(|&byte| byte == b'|').count();
            // A value's line break cut the row: the lines after it complete it. A join that
            // passes the width is no row, and is rejected with every line it took.
            while layout.joins_broken_lines && width < layout.column_count {
                next.clear();
                if !self.read_line(&mut next, layout)? {
                    break;
                }
                line.push(b'\n');
                line.extend_from_slice(&next);
                ensure!(
                    u64::try_from(line.len())? <= layout.max_row_bytes,
                    "joined HUB row exceeds max_row_bytes"
                );
                report.joined_lines += 1;
                width = line.split(|&byte| byte == b'|').count();
            }
            if width != layout.column_count {
                let text = std::str::from_utf8(&line).context("HUB row is not UTF-8")?;
                valid_width(layout, width, report, text)?;
                continue;
            }
            chunk.bytes.extend_from_slice(&line);
            chunk.rows.push((first_line, chunk.bytes.len()));
        }
        self.line = line;
        if chunk.rows.is_empty() {
            return Ok(None);
        }
        chunk.bytes.shrink_to_fit();
        chunk.rows.shrink_to_fit();
        Ok(Some(chunk))
    }

    /// Reads the next physical line into `line` without its line ending and counts it into the
    /// CRC; `false` after the member's last line.
    fn read_line(&mut self, line: &mut Vec<u8>, layout: &Layout) -> anyhow::Result<bool> {
        let read = (&mut self.reader)
            .take(layout.max_row_bytes + 1)
            .read_until(b'\n', line)?;
        if read == 0 {
            return Ok(false);
        }
        ensure!(
            u64::try_from(read)? <= layout.max_row_bytes,
            "HUB row exceeds max_row_bytes"
        );
        self.crc.update(line);
        self.lines_read += 1;
        if line.last() == Some(&b'\n') {
            line.pop();
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(true)
    }

    /// The decoder, for the size checks, and the CRC of every line read.
    fn finish(self) -> (D, u32) {
        (self.reader.into_inner(), self.crc.sum())
    }
}

fn valid_width(
    layout: &Layout,
    count: usize,
    report: &mut Report,
    text: &str,
) -> anyhow::Result<bool> {
    if count == layout.column_count {
        return Ok(true);
    }
    ensure!(
        report.rows_read != 1,
        "first row column count differs from HUB contract: {count}"
    );
    report.rejected_rows += 1;
    *report
        .rejected_row_reasons
        .entry(WRONG_COLUMN_COUNT.to_owned())
        .or_default() += 1;
    if report.rejected_rows <= 5 {
        let sample: String = text.chars().take(160).collect();
        tracing::warn!(
            line = report.rows_read,
            columns = count,
            sample,
            "rejected HUB row with wrong column count"
        );
    }
    Ok(false)
}

/// The row's own 지번, which every HUB layout consumes under these names (`Layout::validate`).
const PRIMARY_PNU: [&str; 5] = ["sigungu_cd", "bjdong_cd", "san_gubun", "bonbeon", "bubeon"];

/// The `SELECT` that maps `staged` to the handoff's rows, with `part` (the rows' part number by
/// their order) to cut the parts by. A field is the row split on every `|`, as the provider
/// writes it; `raw_columns` is the whole split.
fn mapping_select(
    layout: &Layout,
    config: &Config,
    sigungu_crosswalk: &SigunguCrosswalk,
    part_key: &str,
    (first, last): (u64, u64),
) -> anyhow::Result<String> {
    let field = |name: &str| -> anyhow::Result<String> {
        let index = layout
            .columns
            .get(name)
            .context("missing consumed HUB column")?
            .index;
        ensure!(index < layout.column_count, "HUB column index outside row");
        Ok(format!("f[{}]", index + 1))
    };
    let mut columns = layout
        .columns
        .keys()
        .map(|name| Ok(format!("{} AS {name}", field(name)?)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    match &layout.row_key {
        None => {}
        // The row's text exactly: the fields joined back are the row.
        Some(layout::RowKey::Sha256OfRow) => columns.push("sha256(row) AS mgmt_key".to_owned()),
        Some(layout::RowKey::JoinedColumns(names)) => {
            let parts = names
                .iter()
                .map(|name| Ok(trimmed(&field(name)?)))
                .collect::<anyhow::Result<Vec<_>>>()?;
            columns.push(format!("concat_ws('|', {}) AS mgmt_key", parts.join(", ")));
        }
    }
    let placeholders = sigungu_crosswalk
        .placeholders()
        .map(literal)
        .collect::<Vec<_>>();
    let compose = |[sigungu, bjdong, san, bon, bu]: [&str; 5]| -> anyhow::Result<String> {
        let [sigungu, bjdong, bon, bu] =
            [sigungu, bjdong, bon, bu].map(|name| field(name).map(|f| trimmed(&f)));
        let (sigungu, bjdong, bon, bu) = (sigungu?, bjdong?, bon?, bu?);
        let san = trimmed(&field(san)?);
        // `SigunguCrosswalk::is_placeholder`: a declared placeholder, or a 시도's own code (`…000`).
        let placeholder = if placeholders.is_empty() {
            format!("{sigungu} LIKE '%000'")
        } else {
            format!(
                "{sigungu} IN ({}) OR {sigungu} LIKE '%000'",
                placeholders.join(", ")
            )
        };
        // standard_pnu_from_hub_register_codes_via: a placeholder, a part that is not its digits,
        // or a 대지구분 other than 대지 (0) and 산 (1) composes none (ADR 0023, ADR-0142).
        Ok(format!(
            "CASE WHEN regexp_full_match({sigungu}, '[0-9]{{5}}') \
             AND regexp_full_match({bjdong}, '[0-9]{{5}}') \
             AND regexp_full_match({bon}, '[0-9]{{1,4}}') \
             AND regexp_full_match({bu}, '[0-9]{{1,4}}') \
             AND {san} IN ('0', '1') AND NOT ({placeholder}) \
             THEN {sigungu} || {bjdong} || CASE {san} WHEN '0' THEN '1' ELSE '2' END \
             || lpad({bon}, 4, '0') || lpad({bu}, 4, '0') END"
        ))
    };
    // A linked layout composes no PNU (root ADR-0404).
    if layout.parcel_link.is_none() {
        columns.push(format!("{} AS pnu", compose(PRIMARY_PNU)?));
    }
    for (name, inputs) in &layout.extra_pnus {
        columns.push(format!("{} AS {name}", compose(inputs.names())?));
    }
    columns.extend([
        "f AS raw_columns".to_owned(),
        format!("{} AS vintage", literal(&config.vintage)),
        format!("{} AS source_record_id", literal(&config.input_object_key)),
        format!(
            "{} || printf('%04d', part) || {} AS source_part_id",
            literal(part_key),
            literal(HANDOFF_SUFFIX)
        ),
        "line::BIGINT AS source_line_number".to_owned(),
        format!(
            "{} AS source_snapshot_id",
            literal(&config.source_snapshot_id)
        ),
        // To the second, as every other export writes it (2026-11-21: the load refused another form).
        format!(
            "TIMESTAMP {} AS ingested_at_utc",
            literal(&Utc::now().format("%Y-%m-%d %H:%M:%S").to_string())
        ),
        "part".to_owned(),
    ]);
    Ok(format!(
        "SELECT {} FROM (SELECT line, row, string_split(row, '|') AS f, \
         (ordinal - 1) // {} + 1 AS part FROM staged WHERE ordinal BETWEEN {first} AND {last})",
        columns.join(", "),
        layout.rows_per_part
    ))
}
