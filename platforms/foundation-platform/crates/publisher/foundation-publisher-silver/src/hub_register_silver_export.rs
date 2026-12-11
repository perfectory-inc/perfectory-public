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
mod workers;
mod zip_stream;

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Seek, Write},
    path::PathBuf,
};

use anyhow::{ensure, Context};
use chrono::Utc;
use flate2::{write::GzEncoder, Compression, Crc};
use foundation_outbox::{object_storage::WorkStoreSettings, R2ObjectStorage};
use foundation_shared_kernel::{
    pnu::{standard_pnu_from_hub_register_codes_via, SigunguCrosswalk},
    Pnu,
};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::Digest;
use uuid::Uuid;

use crate::silver_handoff_io::{
    bronze_reader, open_sink, open_source, refuse_existing_outputs, HandoffSink, InputSource,
    OutputSink, PendingOutput, SeekableSource, GZIP_LEVEL,
};
use foundation_shared_kernel::settings::{self, setting};
pub use layout::Layout;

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

fn finish_part(writer: GzEncoder<HandoffSink>, key: String, rows: u64) -> anyhow::Result<Part> {
    let bytes = writer
        .finish()
        .context("failed to finish handoff gzip")?
        .finish()?;
    Ok(Part {
        object_key: key,
        rows,
        bytes,
    })
}

/// The rows of one handoff part, as the reader cut them from the ZIP member.
struct Chunk {
    part_number: usize,
    /// The rows' bytes, without their line endings, one after another.
    bytes: Vec<u8>,
    /// Each row's source line number and where its bytes end in `bytes`.
    rows: Vec<(u64, usize)>,
}

/// What a worker wrote for one chunk.
struct Written {
    part_number: usize,
    part: Part,
    pnu_ok: u64,
    extra_pnu_ok: BTreeMap<String, u64>,
}

/// Workers that encode and upload parts beside the reader, sized from the cores and the memory
/// this process may use and the first chunk the reader cut (`workers`).
fn export_workers(layout: &Layout, first: Option<&Chunk>) -> usize {
    let Some(first) = first else {
        return 1;
    };
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let available = crate::process_memory::available_bytes();
    let chunk = workers::chunk_bytes(first.bytes.len(), first.rows.len());
    let workers = workers::export_workers(
        cores,
        available,
        chunk,
        workers::worker_overhead_bytes(layout.max_row_bytes),
    );
    tracing::info!(
        workers,
        cores,
        available_bytes = available,
        chunk_bytes = chunk,
        "HUB export workers sized"
    );
    workers
}

fn convert<R: Read + Seek>(
    source: R,
    config: &Config,
    layout: &Layout,
    sigungu_crosswalk: &SigunguCrosswalk,
    open: impl Fn(&OutputSink) -> anyhow::Result<HandoffSink> + Sync,
) -> anyhow::Result<Report> {
    layout.validate()?;
    let member = zip_stream::open(source, |name| layout.accepts_member(name))?;
    let mut report = Report::new(config, layout);
    report.sigungu_crosswalk = sigungu_crosswalk.provenance().clone();
    let attempt = format!("{}/run={}", config.object_stem()?, Uuid::new_v4());
    // To the second and `Z`, as every other export writes it: the load refuses any other form
    // (2026-11-21: nine lanes failed on `...829434156+00:00`).
    let ingested_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let mut chunks = ChunkReader::new(member.decoder, layout)?;
    // The first chunk is cut before the workers start: its size is what sizes them.
    let first = chunks.next_chunk(layout, &mut report)?;
    let workers = export_workers(layout, first.as_ref());
    let (sender, receiver) = std::sync::mpsc::sync_channel::<Chunk>(workers);
    let receiver = std::sync::Mutex::new(receiver);
    let encode = |chunk: Chunk| {
        write_part(
            &chunk,
            config,
            layout,
            sigungu_crosswalk,
            &attempt,
            &ingested_at,
            &open,
        )
    };
    let (read, written) = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| scope.spawn(|| work(&receiver, &encode)))
            .collect();
        let read = send_chunks(first, &mut chunks, layout, &mut report, &sender);
        // Closing the channel lets every worker finish what was sent and stop.
        drop(sender);
        let mut written = Vec::new();
        let mut failure = None;
        for handle in handles {
            match handle.join() {
                Ok(Ok(parts)) => written.extend(parts),
                Ok(Err(error)) => failure = failure.or(Some(error)),
                Err(_) => {
                    failure = failure.or(Some(anyhow::anyhow!("a HUB export worker panicked")));
                }
            }
        }
        (read, failure.map_or(Ok(written), Err))
    });
    read?;
    let (decoder, crc) = chunks.finish();
    let mut written = written?;
    ensure!(
        decoder.total_in() == member.compressed_bytes
            && decoder.total_out() == member.uncompressed_bytes
            && crc == member.crc32,
        "HUB ZIP CRC/size integrity check failed"
    );
    written.sort_by_key(|part| part.part_number);
    ensure!(
        written
            .iter()
            .enumerate()
            .all(|(index, part)| part.part_number == index + 1),
        "HUB export parts are not contiguous"
    );
    for part in written {
        report.rows_emitted += part.part.rows;
        report.pnu_ok += part.pnu_ok;
        report.pnu_bad += part.part.rows - part.pnu_ok;
        for (name, ok) in part.extra_pnu_ok {
            *report.extra_pnu_ok.entry(name).or_default() += ok;
        }
        report.parts.push(part.part);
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
    next_part: usize,
}

impl<D: Read> ChunkReader<D> {
    fn new(decoder: D, layout: &Layout) -> anyhow::Result<Self> {
        Ok(Self {
            reader: BufReader::with_capacity(64 * 1024, decoder),
            crc: Crc::new(),
            line: Vec::new(),
            lines_read: 0,
            rows_per_part: usize::try_from(layout.rows_per_part)?,
            next_part: 1,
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
            part_number: self.next_part,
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
        self.next_part += 1;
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

/// Sends `first` and every later chunk to the workers, in order.
fn send_chunks<D: Read>(
    first: Option<Chunk>,
    chunks: &mut ChunkReader<D>,
    layout: &Layout,
    report: &mut Report,
    sender: &std::sync::mpsc::SyncSender<Chunk>,
) -> anyhow::Result<()> {
    let mut next = first;
    while let Some(chunk) = next {
        sender
            .send(chunk)
            .map_err(|_| anyhow::anyhow!("every HUB export worker stopped"))?;
        next = chunks.next_chunk(layout, report)?;
    }
    Ok(())
}

/// One worker: writes every chunk it receives until the channel closes. After a failure it keeps
/// receiving and dropping chunks, so the reader never waits on a channel nobody drains.
fn work(
    receiver: &std::sync::Mutex<std::sync::mpsc::Receiver<Chunk>>,
    encode: &(impl Fn(Chunk) -> anyhow::Result<Written> + Sync),
) -> anyhow::Result<Vec<Written>> {
    let mut written = Vec::new();
    let mut failure = None;
    loop {
        let next = receiver
            .lock()
            .map_err(|_| anyhow::anyhow!("a HUB export worker panicked"))?
            .recv();
        let Ok(chunk) = next else { break };
        if failure.is_none() {
            match encode(chunk) {
                Ok(part) => written.push(part),
                Err(error) => failure = Some(error),
            }
        }
    }
    failure.map_or(Ok(written), Err)
}

fn write_part(
    chunk: &Chunk,
    config: &Config,
    layout: &Layout,
    sigungu_crosswalk: &SigunguCrosswalk,
    attempt: &str,
    ingested_at: &str,
    open: &impl Fn(&OutputSink) -> anyhow::Result<HandoffSink>,
) -> anyhow::Result<Written> {
    let output = config.output(&format!(
        "{attempt}/part-{:04}{}",
        chunk.part_number, layout.handoff_suffix
    ));
    let part_key = output_name(&output);
    let mut writer = GzEncoder::new(open(&output)?, Compression::new(GZIP_LEVEL));
    let mut pnu_ok = 0;
    let mut extra_pnu_ok = BTreeMap::<String, u64>::new();
    let mut start = 0;
    for &(line_number, end) in &chunk.rows {
        let text = std::str::from_utf8(&chunk.bytes[start..end]).context("HUB row is not UTF-8")?;
        start = end;
        let fields: Vec<_> = text.split('|').collect();
        let (row, ok, extra) = make_row(
            layout,
            config,
            sigungu_crosswalk,
            &fields,
            line_number,
            &part_key,
            ingested_at,
        )?;
        pnu_ok += u64::from(ok);
        for name in extra {
            *extra_pnu_ok.entry(name.to_owned()).or_default() += 1;
        }
        serde_json::to_writer(&mut writer, &row)?;
        writer.write_all(b"\n")?;
    }
    let rows = u64::try_from(chunk.rows.len())?;
    Ok(Written {
        part_number: chunk.part_number,
        part: finish_part(writer, part_key, rows)?,
        pnu_ok,
        extra_pnu_ok,
    })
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

/// One handoff row, whether it got its `pnu`, and the extra PNU columns that got one.
fn make_row<'l>(
    layout: &'l Layout,
    config: &Config,
    sigungu_crosswalk: &SigunguCrosswalk,
    fields: &[&str],
    line_number: u64,
    part_key: &str,
    ingested_at: &str,
) -> anyhow::Result<(Value, bool, Vec<&'l str>)> {
    // A linked layout composes no PNU (root ADR-0404): every row counts as `pnu_bad`, so the
    // manifest's row accounting holds unchanged.
    let pnu = match layout.parcel_link {
        Some(_) => None,
        None => compose_pnu(layout, sigungu_crosswalk, fields, PRIMARY_PNU)?,
    };
    let pnu_ok = pnu.is_some();
    let mut row = serde_json::Map::new();
    for name in layout.columns.keys() {
        row.insert(name.clone(), json!(layout.value(fields, name)?));
    }
    match &layout.row_key {
        None => {}
        Some(layout::RowKey::Sha256OfRow) => {
            // The fields joined back are the row's text exactly: it was split on every `|`.
            let digest = sha2::Sha256::digest(fields.join("|").as_bytes());
            row.insert("mgmt_key".into(), json!(format!("{digest:x}")));
        }
        Some(layout::RowKey::JoinedColumns(names)) => {
            let parts = names
                .iter()
                .map(|name| layout.value(fields, name).map(str::trim))
                .collect::<anyhow::Result<Vec<_>>>()?;
            row.insert("mgmt_key".into(), json!(parts.join("|")));
        }
    }
    let mut extra_ok = Vec::new();
    for (name, inputs) in &layout.extra_pnus {
        // Another parcel's 지번 often keeps a 시군구 code retired since (부속지번 2026-10: codes the
        // registers' own 지번 never use). The crosswalk refusing one leaves this PNU null and
        // counted, not the run failed; the raw codes stay for the resolver (root ADR-0395 §3).
        let extra = compose_pnu(layout, sigungu_crosswalk, fields, inputs.names())
            .ok()
            .flatten();
        if extra.is_some() {
            extra_ok.push(name.as_str());
        }
        row.insert(name.clone(), json!(extra));
    }
    row.extend(GENERATED_COLUMNS.into_iter().map(str::to_owned).zip([
        json!(pnu),
        json!(fields),
        json!(config.vintage),
        json!(config.input_object_key),
        json!(part_key),
        json!(line_number),
        json!(config.source_snapshot_id),
        json!(ingested_at),
    ]));
    if layout.parcel_link.is_some() {
        row.remove("pnu");
    }
    Ok((Value::Object(row), pnu_ok, extra_ok))
}

/// The row's own 지번, which every HUB layout consumes under these names (`Layout::validate`).
const PRIMARY_PNU: [&str; 5] = ["sigungu_cd", "bjdong_cd", "san_gubun", "bonbeon", "bubeon"];

fn compose_pnu(
    layout: &Layout,
    sigungu_crosswalk: &SigunguCrosswalk,
    fields: &[&str],
    [sigungu, bjdong, san, bon, bu]: [&str; 5],
) -> anyhow::Result<Option<String>> {
    let sigungu = layout.value(fields, sigungu)?.trim();
    let bjdong = layout.value(fields, bjdong)?.trim();
    let bon = layout.value(fields, bon)?.trim();
    let bu = layout.value(fields, bu)?.trim();
    if ![(sigungu, 5, 5), (bjdong, 5, 5), (bon, 1, 4), (bu, 1, 4)]
        .into_iter()
        .all(|(value, min, max)| {
            (min..=max).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
        })
    {
        return Ok(None);
    }
    Ok(standard_pnu_from_hub_register_codes_via(
        sigungu_crosswalk,
        sigungu,
        bjdong,
        layout.value(fields, san)?,
        bon,
        bu,
    )?
    .and_then(|value| Pnu::parse(value).ok())
    .map(String::from))
}
