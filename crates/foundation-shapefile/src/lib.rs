//! Streaming access to zipped shapefile datasets owned by Foundation Platform.

use std::{
    collections::BTreeMap,
    fmt,
    io::{self, Cursor, Read, Seek, SeekFrom},
};

use anyhow::{bail, Context};
use encoding_rs::Encoding;
use geo_types::MultiPolygon;
use proj4rs::{proj::Proj, transform::transform};
use serde_json::{json, Value as JsonValue};
use shapefile::{
    dbase::{self, encoding::EncodingRs, FieldValue},
    Shape, ShapeReader,
};
use zip::ZipArchive;

const EPSG_4326_PROJ: &str = "+proj=longlat +ellps=WGS84 +datum=WGS84 +no_defs";
// public-repository-safety: reviewed-runtime-coordinate — these are the belt central
// meridians the PRJ validator accepts, not sample data.
const SUPPORTED_CENTRAL_MERIDIANS: [f64; 4] = [125.0, 127.0, 129.0, 131.0]; // public-repository-safety: reviewed-runtime-coordinate
                                                                            // public-repository-safety: reviewed-runtime-coordinate — the one national grid the 주소정보 전자지도
                                                                            // is drawn in (GRS80 UTM-K, EPSG:5179: tmerc, k 0.9996, x_0 1,000,000, y_0 2,000,000).
const UTM_K_CENTRAL_MERIDIAN: f64 = 127.5; // public-repository-safety: reviewed-runtime-coordinate
const REQUIRED_MEMBER_EXTENSIONS: [&str; 4] = ["shp", "shx", "dbf", "prj"];
/// The member naming the DBF encoding: `.cpg`, or else `.cst`, which the 국가공간정보 files carry instead
/// (the 읍면동 boundary ZIPs of dataset 30603 hold `EUC-KR` in a `.cst` and no `.cpg`).
const ENCODING_MEMBER_EXTENSIONS: [&str; 2] = ["cpg", "cst"];

type InMemoryShapefileReader = shapefile::Reader<Cursor<Vec<u8>>, Cursor<Vec<u8>>>;

type ForwardShapefileReader<S, D> = shapefile::Reader<ForwardOnlySeek<S>, ForwardOnlySeek<D>>;

/// Metadata established before any feature is emitted from a zipped shapefile dataset.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShapefileMetadata {
    /// Basename shared by the shapefile members.
    pub dataset_name: String,
    /// Exact nonblank label read from the `.cpg` member.
    pub cpg_label: String,
    /// Projected CRS name read from the `.prj` WKT root.
    pub source_crs_name: String,
    /// Shape count declared by the `.shx` index.
    pub shape_count: u64,
    /// Record count declared by the `.dbf` header.
    pub dbf_record_count: u64,
    /// Sum of uncompressed bytes held for `.shp`, `.shx`, and `.dbf` seekable readers.
    pub seekable_member_bytes: u64,
}

/// One shapefile geometry and its matching dBase attribute record.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapefileFeature {
    record: dbase::Record,
    geometry: JsonValue,
}

/// Metadata established before a forward-only SHP/DBF pair emits any feature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SequentialShapefileMetadata {
    /// Basename shared by the shapefile members.
    pub dataset_name: String,
    /// Exact nonblank label read from the `.cpg` member.
    pub cpg_label: String,
    /// Projected CRS name read from the `.prj` WKT root.
    pub source_crs_name: String,
    /// Byte length declared by the SHP main header.
    pub shp_declared_bytes: u64,
    /// Record count declared by the DBF header.
    pub dbf_record_count: u64,
}

/// A feature-at-a-time shapefile reader over forward-only SHP and DBF streams.
///
/// The adapter deliberately has no SHX input. It gives the upstream `shapefile` and `dbase`
/// decoders only a forward-seek facade, so their format parsing remains the SSOT while random
/// access and whole-member buffering are structurally unavailable.
pub struct SequentialShapefileReader<S: Read, D: Read> {
    reader: ForwardShapefileReader<S, D>,
    projection: SourceProjection,
    metadata: SequentialShapefileMetadata,
}

impl<S: Read, D: Read> fmt::Debug for SequentialShapefileReader<S, D> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SequentialShapefileReader")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}

impl<S: Read, D: Read> SequentialShapefileReader<S, D> {
    /// Opens one SHP/DBF pair without an SHX index or a seekable backing store.
    ///
    /// # Errors
    /// Returns an error for blank dataset metadata, unknown CPG, unsupported PRJ, invalid SHP/DBF
    /// headers, a backward-seek attempt by a decoder, or a count mismatch during iteration.
    pub fn new(
        shp: S,
        dbf: D,
        dataset_name: &str,
        prj: &str,
        cpg_label: &str,
    ) -> anyhow::Result<Self> {
        let dataset_name = dataset_name.trim();
        if dataset_name.is_empty() {
            bail!("shapefile dataset basename must not be blank");
        }
        let cpg_label = cpg_label.trim();
        if cpg_label.is_empty() {
            bail!("CPG member must not be blank");
        }
        let encoding = encoding_from_cpg(cpg_label)?;
        let projection = SourceProjection::from_prj(prj)?;
        let shape_reader = ShapeReader::new(ForwardOnlySeek::new(shp))
            .context("failed to open forward-only SHP member")?;
        let shp_declared_bytes = u64::try_from(shape_reader.header().file_length)
            .context("SHP declared a negative file length")?
            .checked_mul(2)
            .context("SHP declared byte length overflow")?;
        let dbase_reader = dbase::ReaderBuilder::new()
            .with_encoding(EncodingRs::from(encoding))
            .build(ForwardOnlySeek::new(dbf))
            .context("failed to open forward-only DBF member with CPG encoding")?;
        let dbf_record_count = u64::from(dbase_reader.header().num_records);
        let metadata = SequentialShapefileMetadata {
            dataset_name: dataset_name.to_owned(),
            cpg_label: cpg_label.to_owned(),
            source_crs_name: projection.source_name().to_owned(),
            shp_declared_bytes,
            dbf_record_count,
        };
        Ok(Self {
            reader: shapefile::Reader::new(shape_reader, dbase_reader),
            projection,
            metadata,
        })
    }

    /// Returns immutable source metadata established when the streams were opened.
    #[must_use]
    pub const fn metadata(&self) -> &SequentialShapefileMetadata {
        &self.metadata
    }

    /// Visits every matching shape/record pair without collecting the feature set.
    ///
    /// # Errors
    /// Returns an error when decoding, projection, the visitor, or the final SHP/DBF count check
    /// fails.
    pub fn for_each_feature<F>(&mut self, visitor: F) -> anyhow::Result<u64>
    where
        F: FnMut(ShapefileFeature) -> anyhow::Result<()>,
    {
        visit_features(
            &mut self.reader,
            &self.projection,
            self.metadata.dbf_record_count,
            visitor,
        )
    }
}

impl ShapefileFeature {
    /// Reads a nullable dBase character field without guessing its type.
    ///
    /// Blank and null cells return `None`; an absent column or a non-character column is a schema
    /// error.
    ///
    /// # Errors
    /// Returns an error when the field is absent or not a character field.
    pub fn optional_text(&self, field_name: &str) -> anyhow::Result<Option<&str>> {
        match self.record.get(field_name) {
            Some(FieldValue::Character(Some(value))) => {
                let trimmed = value.trim();
                Ok((!trimmed.is_empty()).then_some(trimmed))
            }
            Some(FieldValue::Character(None)) => Ok(None),
            None => bail!("shapefile field {field_name} is absent from the DBF schema"),
            Some(_) => bail!("shapefile field {field_name} is not character data"),
        }
    }

    /// Reads a required nonblank dBase character field without guessing its type.
    ///
    /// # Errors
    /// Returns an error when the field is absent, null, blank, or not a character field.
    pub fn required_text(&self, field_name: &str) -> anyhow::Result<&str> {
        self.optional_text(field_name)?
            .with_context(|| format!("required shapefile field {field_name} is null or blank"))
    }

    /// Every dBase cell of this feature by column name, as JSON, for a reader that keeps a layer's
    /// columns as the provider wrote them: text without its space and NUL padding (blank is
    /// null), a whole number as an integer, other numbers as numbers, a date as `YYYY-MM-DD`.
    #[must_use]
    pub fn attributes(&self) -> serde_json::Map<String, JsonValue> {
        record_attributes(self.record.clone())
    }

    /// Returns the EPSG:4326 `GeoJSON` geometry for this feature: a `MultiPolygon` for a polygon
    /// shape, a `MultiLineString` for a polyline and a `Point` for a point.
    #[must_use]
    pub const fn geometry(&self) -> &JsonValue {
        &self.geometry
    }
}

/// A direct-from-ZIP, feature-at-a-time shapefile reader.
pub struct ZipShapefileReader {
    reader: InMemoryShapefileReader,
    projection: SourceProjection,
    metadata: ShapefileMetadata,
}

impl fmt::Debug for ZipShapefileReader {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ZipShapefileReader")
            .field("metadata", &self.metadata)
            .finish_non_exhaustive()
    }
}

impl ZipShapefileReader {
    /// Opens exactly one complete shapefile dataset from a ZIP source.
    ///
    /// Compressed members are never extracted to disk. The three readers that require seeking
    /// (`.shp`, `.shx`, and `.dbf`) are decompressed into bounded per-member buffers; features are
    /// subsequently decoded and emitted one at a time.
    ///
    /// # Errors
    /// Returns an error for an invalid ZIP, missing/ambiguous members, unknown CPG, unsupported
    /// PRJ, invalid shapefile headers, or mismatched shape/DBF counts.
    pub fn new<R>(source: R) -> anyhow::Result<Self>
    where
        R: Read + Seek,
    {
        let mut archive = ZipArchive::new(source).context("failed to open shapefile ZIP")?;
        let members = discover_members(&mut archive)?;
        let shp = read_member(&mut archive, members.index("shp")?)?;
        let shx = read_member(&mut archive, members.index("shx")?)?;
        let dbf = read_member(&mut archive, members.index("dbf")?)?;
        let prj = read_text_member(&mut archive, members.index("prj")?, "PRJ")?;
        let cpg_label = read_text_member(&mut archive, members.encoding_index()?, "CPG")?;
        let encoding = encoding_from_cpg(&cpg_label)?;
        let projection = SourceProjection::from_prj(&prj)?;

        let shape_reader = ShapeReader::with_shx(Cursor::new(shp), Cursor::new(shx))
            .context("failed to open SHP/SHX members")?;
        let shape_count = u64::try_from(
            shape_reader
                .shape_count()
                .context("failed to count SHX shapes")?,
        )
        .context("shape count overflow")?;
        let dbase_reader = dbase::ReaderBuilder::new()
            .with_encoding(EncodingRs::from(encoding))
            .build(Cursor::new(dbf))
            .context("failed to open DBF member with CPG encoding")?;
        let dbf_record_count = u64::from(dbase_reader.header().num_records);
        if shape_count != dbf_record_count {
            bail!(
                "shapefile shape/DBF count mismatch: shapes={shape_count}, dbf_records={dbf_record_count}"
            );
        }
        let seekable_member_bytes = members.seekable_member_bytes;
        let metadata = ShapefileMetadata {
            dataset_name: members.dataset_name,
            cpg_label,
            source_crs_name: projection.source_name().to_owned(),
            shape_count,
            dbf_record_count,
            seekable_member_bytes,
        };

        Ok(Self {
            reader: shapefile::Reader::new(shape_reader, dbase_reader),
            projection,
            metadata,
        })
    }

    /// Returns immutable source metadata established when the archive was opened.
    #[must_use]
    pub const fn metadata(&self) -> &ShapefileMetadata {
        &self.metadata
    }

    /// Visits each matching shape/record pair without collecting the feature set.
    ///
    /// # Errors
    /// Returns an error when a source row cannot be read or transformed, when the visitor fails,
    /// or when iteration does not produce the counts declared by SHX/DBF metadata.
    pub fn for_each_feature<F>(&mut self, mut visitor: F) -> anyhow::Result<u64>
    where
        F: FnMut(ShapefileFeature) -> anyhow::Result<()>,
    {
        visit_features(
            &mut self.reader,
            &self.projection,
            self.metadata.dbf_record_count,
            &mut visitor,
        )
    }
}

/// Visits every record of one DBF stream in order without reading a shape: an attribute layer's
/// columns, as [`ShapefileFeature::attributes`] gives them, from a ZIP member that cannot seek.
///
/// # Errors
/// Returns an error for an unknown CPG, an invalid DBF header, a record that does not decode, a
/// failed visitor, or fewer records than the header declares.
pub fn for_each_dbf_record<D, F>(dbf: D, cpg_label: &str, mut visitor: F) -> anyhow::Result<u64>
where
    D: Read,
    F: FnMut(serde_json::Map<String, JsonValue>) -> anyhow::Result<()>,
{
    let encoding = encoding_from_cpg(cpg_label.trim())?;
    let mut reader = dbase::ReaderBuilder::new()
        .with_encoding(EncodingRs::from(encoding))
        .build(ForwardOnlySeek::new(dbf))
        .context("failed to open forward-only DBF member with CPG encoding")?;
    let expected = u64::from(reader.header().num_records);
    let mut count = 0_u64;
    for record in reader.iter_records() {
        let record = record
            .with_context(|| format!("failed to read DBF record at zero-based index {count}"))?;
        visitor(record_attributes(record))
            .with_context(|| format!("DBF record visitor failed at zero-based index {count}"))?;
        count += 1;
    }
    if count != expected {
        bail!("DBF declared {expected} records and held {count}");
    }
    Ok(count)
}

/// A DBF record's cells by column name, as JSON ([`ShapefileFeature::attributes`]).
fn record_attributes(record: dbase::Record) -> serde_json::Map<String, JsonValue> {
    let number = |value: f64| {
        if value.fract() == 0.0 && value.abs() < 9.0e15 {
            #[allow(clippy::cast_possible_truncation)] // whole and below 2^53
            let whole = value as i64;
            json!(whole)
        } else {
            json!(value)
        }
    };
    record
        .into_iter()
        .map(|(name, value)| {
            let value = match value {
                FieldValue::Character(text) => text
                    .map(|text| {
                        text.trim_matches(|c: char| c == '\0' || c.is_whitespace())
                            .to_owned()
                    })
                    .filter(|text| !text.is_empty())
                    .map_or(JsonValue::Null, JsonValue::String),
                FieldValue::Numeric(value) => value.map_or(JsonValue::Null, number),
                FieldValue::Float(value) => {
                    value.map_or(JsonValue::Null, |value| number(f64::from(value)))
                }
                FieldValue::Integer(value) => json!(value),
                FieldValue::Double(value) | FieldValue::Currency(value) => number(value),
                FieldValue::Logical(value) => value.map_or(JsonValue::Null, JsonValue::Bool),
                FieldValue::Date(value) => value.map_or(JsonValue::Null, |date| {
                    json!(format!(
                        "{:04}-{:02}-{:02}",
                        date.year(),
                        date.month(),
                        date.day()
                    ))
                }),
                FieldValue::Memo(text) => JsonValue::String(text),
                FieldValue::DateTime(value) => JsonValue::String(format!("{value:?}")),
            };
            (name, value)
        })
        .collect()
}

fn visit_features<T, D, F>(
    reader: &mut shapefile::Reader<T, D>,
    projection: &SourceProjection,
    expected_count: u64,
    mut visitor: F,
) -> anyhow::Result<u64>
where
    T: Read + Seek,
    D: Read + Seek,
    F: FnMut(ShapefileFeature) -> anyhow::Result<()>,
{
    let mut count = 0_u64;
    for result in reader.iter_shapes_and_records() {
        let (shape, record) = result.with_context(|| {
            format!("failed to read shapefile feature at zero-based index {count}")
        })?;
        let geometry = shape_to_epsg4326_geojson(projection, shape).with_context(|| {
            format!("failed to transform shapefile feature at zero-based index {count}")
        })?;
        visitor(ShapefileFeature { record, geometry }).with_context(|| {
            format!("shapefile feature visitor failed at zero-based index {count}")
        })?;
        count += 1;
    }
    if count != expected_count {
        bail!(
            "shapefile shape/DBF count mismatch after sequential iteration: shapes={count}, dbf_records={expected_count}"
        );
    }
    Ok(count)
}

#[derive(Debug)]
struct ForwardOnlySeek<R> {
    inner: R,
    position: u64,
}

impl<R> ForwardOnlySeek<R> {
    const fn new(inner: R) -> Self {
        Self { inner, position: 0 }
    }
}

impl<R: Read> Read for ForwardOnlySeek<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buffer)?;
        self.position = self.position.checked_add(read as u64).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "stream position overflow")
        })?;
        Ok(read)
    }
}

impl<R: Read> Seek for ForwardOnlySeek<R> {
    fn seek(&mut self, seek_from: SeekFrom) -> io::Result<u64> {
        let target = match seek_from {
            SeekFrom::Start(target) => target,
            SeekFrom::Current(offset) if offset >= 0 => self
                .position
                .checked_add_signed(offset)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "seek overflow"))?,
            SeekFrom::Current(_) | SeekFrom::End(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "forward-only shapefile stream cannot seek backward or from end",
                ))
            }
        };
        if target < self.position {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "forward-only shapefile stream cannot seek backward",
            ));
        }
        let mut remaining = target - self.position;
        let mut discard = [0_u8; 8 * 1024];
        while remaining > 0 {
            let wanted = usize::try_from(remaining.min(discard.len() as u64)).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidInput, "seek distance overflow")
            })?;
            self.read_exact(&mut discard[..wanted])?;
            remaining -= wanted as u64;
        }
        Ok(self.position)
    }
}

#[derive(Debug)]
struct ArchiveMembers {
    dataset_name: String,
    indexes: BTreeMap<String, usize>,
    seekable_member_bytes: u64,
}

impl ArchiveMembers {
    fn index(&self, extension: &str) -> anyhow::Result<usize> {
        self.indexes
            .get(extension)
            .copied()
            .with_context(|| format!("shapefile ZIP is missing .{extension} member"))
    }

    /// The encoding member: `.cpg` when the dataset has one, else its `.cst`.
    fn encoding_index(&self) -> anyhow::Result<usize> {
        self.index("cpg").or_else(|_| self.index("cst"))
    }
}

fn discover_members<R>(archive: &mut ZipArchive<R>) -> anyhow::Result<ArchiveMembers>
where
    R: Read + Seek,
{
    let mut datasets = BTreeMap::<String, BTreeMap<String, (usize, u64)>>::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .with_context(|| format!("failed to inspect ZIP member {index}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .with_context(|| format!("failed to decode the name of ZIP member {index}"))?;
        let Some((base, extension)) = name.rsplit_once('.') else {
            continue;
        };
        let extension = extension.to_ascii_lowercase();
        if !REQUIRED_MEMBER_EXTENSIONS.contains(&extension.as_str())
            && !ENCODING_MEMBER_EXTENSIONS.contains(&extension.as_str())
        {
            continue;
        }
        let entries = datasets.entry(base.to_owned()).or_default();
        if entries
            .insert(extension.clone(), (index, entry.size()))
            .is_some()
        {
            bail!("shapefile ZIP contains duplicate .{extension} member for {base}");
        }
    }
    let mut complete = datasets
        .into_iter()
        .filter(|(_, members)| {
            REQUIRED_MEMBER_EXTENSIONS
                .iter()
                .all(|extension| members.contains_key(*extension))
                && ENCODING_MEMBER_EXTENSIONS
                    .iter()
                    .any(|extension| members.contains_key(*extension))
        })
        .collect::<Vec<_>>();
    if complete.len() != 1 {
        bail!(
            "shapefile ZIP must contain exactly one complete .shp/.shx/.dbf/.prj/.cpg (or .cst) dataset; found {}",
            complete.len()
        );
    }
    let (base, raw_indexes) = complete.pop().context("complete dataset disappeared")?;
    let dataset_name = base
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .context("shapefile dataset basename is empty")?
        .to_owned();
    let seekable_member_bytes = ["shp", "shx", "dbf"]
        .into_iter()
        .map(|extension| raw_indexes[extension].1)
        .sum();
    let indexes = raw_indexes
        .into_iter()
        .map(|(extension, (index, _))| (extension, index))
        .collect();
    Ok(ArchiveMembers {
        dataset_name,
        indexes,
        seekable_member_bytes,
    })
}

fn read_member<R>(archive: &mut ZipArchive<R>, index: usize) -> anyhow::Result<Vec<u8>>
where
    R: Read + Seek,
{
    let mut entry = archive
        .by_index(index)
        .with_context(|| format!("failed to open ZIP member {index}"))?;
    let name = entry
        .name()
        .with_context(|| format!("failed to decode the name of ZIP member {index}"))?
        .into_owned();
    let capacity =
        usize::try_from(entry.size()).context("ZIP member size exceeds address space")?;
    let mut bytes = Vec::with_capacity(capacity);
    entry
        .read_to_end(&mut bytes)
        .with_context(|| format!("failed to read ZIP member {name}"))?;
    if bytes.len() != capacity {
        bail!(
            "ZIP member {name} length mismatch: declared={capacity}, read={}",
            bytes.len()
        );
    }
    Ok(bytes)
}

fn read_text_member<R>(
    archive: &mut ZipArchive<R>,
    index: usize,
    label: &str,
) -> anyhow::Result<String>
where
    R: Read + Seek,
{
    let bytes = read_member(archive, index)?;
    let value = std::str::from_utf8(&bytes)
        .with_context(|| format!("{label} member must be UTF-8/ASCII text"))?
        .trim_start_matches('\u{feff}')
        .trim();
    if value.is_empty() {
        bail!("{label} member must not be blank");
    }
    Ok(value.to_owned())
}

fn encoding_from_cpg(label: &str) -> anyhow::Result<&'static Encoding> {
    let normalized = label.trim();
    let encoding = match normalized.to_ascii_lowercase().as_str() {
        "949" | "cp949" | "ms949" => Some(encoding_rs::EUC_KR),
        _ => Encoding::for_label(normalized.as_bytes()),
    };
    encoding.with_context(|| format!("unsupported CPG encoding label: {normalized}"))
}

fn shape_to_epsg4326_geojson(
    projection: &SourceProjection,
    shape: Shape,
) -> anyhow::Result<JsonValue> {
    let project = |x: f64, y: f64| {
        projection
            .to_epsg4326(x, y)
            .map(|(longitude, latitude)| vec![longitude, latitude])
    };
    let lines = |parts: Vec<Vec<(f64, f64)>>| -> anyhow::Result<JsonValue> {
        let coordinates = parts
            .into_iter()
            .map(|part| {
                part.into_iter()
                    .map(|(x, y)| project(x, y))
                    .collect::<anyhow::Result<Vec<_>>>()
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(json!({"type": "MultiLineString", "coordinates": coordinates}))
    };
    let polygons: MultiPolygon<f64> = match shape {
        Shape::Point(point) => {
            return Ok(json!({"type": "Point", "coordinates": project(point.x, point.y)?}));
        }
        Shape::PointM(point) => {
            return Ok(json!({"type": "Point", "coordinates": project(point.x, point.y)?}));
        }
        Shape::PointZ(point) => {
            return Ok(json!({"type": "Point", "coordinates": project(point.x, point.y)?}));
        }
        Shape::Polyline(line) => {
            return lines(
                line.parts()
                    .iter()
                    .map(|part| part.iter().map(|p| (p.x, p.y)).collect())
                    .collect(),
            );
        }
        Shape::PolylineM(line) => {
            return lines(
                line.parts()
                    .iter()
                    .map(|part| part.iter().map(|p| (p.x, p.y)).collect())
                    .collect(),
            );
        }
        Shape::PolylineZ(line) => {
            return lines(
                line.parts()
                    .iter()
                    .map(|part| part.iter().map(|p| (p.x, p.y)).collect())
                    .collect(),
            );
        }
        Shape::Polygon(polygon) => polygon
            .try_into()
            .context("failed to convert Polygon rings")?,
        Shape::PolygonM(polygon) => polygon
            .try_into()
            .context("failed to convert PolygonM rings")?,
        Shape::PolygonZ(polygon) => polygon
            .try_into()
            .context("failed to convert PolygonZ rings")?,
        _ => {
            bail!("shapefile feature geometry must be a Point, Polyline or Polygon (plain, M or Z)")
        }
    };
    let coordinates = polygons
        .0
        .into_iter()
        .map(|polygon| {
            let (exterior, interiors) = polygon.into_inner();
            std::iter::once(exterior)
                .chain(interiors)
                .map(|ring| {
                    ring.0
                        .into_iter()
                        .map(|coordinate| {
                            projection
                                .to_epsg4326(coordinate.x, coordinate.y)
                                .map(|(longitude, latitude)| vec![longitude, latitude])
                        })
                        .collect::<anyhow::Result<Vec<_>>>()
                })
                .collect::<anyhow::Result<Vec<_>>>()
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(json!({
        "type": "MultiPolygon",
        "coordinates": coordinates
    }))
}

/// A validated Korea projection read from a shapefile `.prj` member: a Korea 2000 2010 belt (the
/// `VWorld` exports) or the national UTM-K grid (EPSG:5179, the 주소정보 전자지도).
pub struct SourceProjection {
    source_name: String,
    source: Proj,
    target: Proj,
}

impl fmt::Debug for SourceProjection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SourceProjection")
            .field("source_name", &self.source_name)
            .finish_non_exhaustive()
    }
}

impl SourceProjection {
    /// Parses and validates a shapefile WKT projection definition.
    ///
    /// # Errors
    /// Returns an error when WKT parsing fails or the CRS is neither one of the GRS80 Korea 2000
    /// 2010 Transverse Mercator belts used by `VWorld` spatial-file exports nor GRS80 UTM-K.
    pub fn from_prj(wkt: &str) -> anyhow::Result<Self> {
        let source_name =
            projected_crs_name(wkt).context("PRJ is not a supported Korea 2000 2010 belt")?;
        let proj_string = proj4wkt::wkt_to_projstring(wkt)
            .context("failed to parse shapefile PRJ as WKT1/WKT2")?;
        validate_supported_korea_projection(&proj_string)?;
        let source = Proj::from_proj_string(&proj_string)
            .context("failed to initialize source projection from PRJ")?;
        let target = Proj::from_proj_string(EPSG_4326_PROJ)
            .context("failed to initialize EPSG:4326 target projection")?;
        Ok(Self {
            source_name,
            source,
            target,
        })
    }

    /// Returns the CRS name declared at the root of the `.prj` WKT.
    #[must_use]
    pub fn source_name(&self) -> &str {
        &self.source_name
    }

    /// Reprojects one source easting/northing coordinate into EPSG:4326 longitude/latitude.
    ///
    /// # Errors
    /// Returns an error when projection fails or produces non-finite coordinates.
    pub fn to_epsg4326(&self, easting: f64, northing: f64) -> anyhow::Result<(f64, f64)> {
        let mut coordinate = (easting, northing, 0.0_f64);
        transform(&self.source, &self.target, &mut coordinate)
            .context("coordinate transformation to EPSG:4326 failed")?;
        let longitude = coordinate.0.to_degrees();
        let latitude = coordinate.1.to_degrees();
        if !longitude.is_finite() || !latitude.is_finite() {
            bail!("coordinate transformation to EPSG:4326 produced non-finite output");
        }
        Ok((longitude, latitude))
    }
}

fn projected_crs_name(wkt: &str) -> anyhow::Result<String> {
    let trimmed = wkt.trim_start_matches('\u{feff}').trim();
    let prefix = ["PROJCS[\"", "PROJCRS[\""]
        .into_iter()
        .find(|prefix| trimmed.starts_with(prefix))
        .context("PRJ must declare a projected CRS")?;
    let rest = &trimmed[prefix.len()..];
    let end = rest
        .find('"')
        .context("PRJ projected CRS name is not closed")?;
    let name = &rest[..end];
    if name.is_empty() {
        bail!("PRJ projected CRS name must not be empty");
    }
    Ok(name.to_owned())
}

fn validate_supported_korea_projection(proj_string: &str) -> anyhow::Result<()> {
    let params = proj_parameters(proj_string);
    // UTM-K's datum is the ITRF2000-based Korean datum: its PRJ names D_ITRF_2000 and no shift, so
    // the shift may be absent as well as the identity (it is never a real shift).
    let utm_k = params.get("proj").is_some_and(|value| *value == "tmerc")
        && numeric_param_is(&params, "lat_0", 38.0)
        && (numeric_param_is(&params, "k", 0.9996) || numeric_param_is(&params, "k_0", 0.9996))
        && numeric_param_is(&params, "x_0", 1_000_000.0)
        && numeric_param_is(&params, "y_0", 2_000_000.0)
        && numeric_param_is(&params, "a", 6_378_137.0)
        && numeric_param_is(&params, "rf", 298.257_222_101)
        && numeric_param_is(&params, "lon_0", UTM_K_CENTRAL_MERIDIAN)
        && params
            .get("towgs84")
            .is_none_or(|value| is_null_towgs84(value));
    if utm_k {
        return Ok(());
    }
    let supported = params.get("proj").is_some_and(|value| *value == "tmerc")
        && numeric_param_is(&params, "lat_0", 38.0)
        && (numeric_param_is(&params, "k", 1.0) || numeric_param_is(&params, "k_0", 1.0))
        && numeric_param_is(&params, "x_0", 200_000.0)
        && numeric_param_is(&params, "y_0", 600_000.0)
        && numeric_param_is(&params, "a", 6_378_137.0)
        && numeric_param_is(&params, "rf", 298.257_222_101)
        && numeric_param_in(&params, "lon_0", &SUPPORTED_CENTRAL_MERIDIANS)
        && params
            .get("towgs84")
            .is_some_and(|value| is_null_towgs84(value));
    if !supported {
        bail!(
            "PRJ is not a supported Korea 2000 2010 belt (GRS80 tmerc, lon_0 125/127/129/131) or UTM-K; parsed definition: {proj_string}"
        );
    }
    Ok(())
}

fn proj_parameters(proj_string: &str) -> BTreeMap<&str, &str> {
    proj_string
        .split_ascii_whitespace()
        .filter_map(|part| part.strip_prefix('+')?.split_once('='))
        .collect()
}

/// Reports whether a `+towgs84=` list is the seven-term identity.
///
/// The same Korea 2000 belt reaches us in two PRJ dialects, and the projection library renders
/// their datum shifts as `0,0,0,0,0,0,0` and `0.0,0.0,0.0,0.0,0.0,0.0,0.0`. Comparing the text
/// refused sixteen of 272 national extracts over notation, not over a different datum.
fn is_null_towgs84(value: &str) -> bool {
    let mut terms = 0_usize;
    for term in value.split(',') {
        let Ok(parsed) = term.trim().parse::<f64>() else {
            return false;
        };
        if parsed.abs() >= 1e-9 {
            return false;
        }
        terms += 1;
    }
    terms == 7
}

fn numeric_param_is(params: &BTreeMap<&str, &str>, name: &str, expected: f64) -> bool {
    params
        .get(name)
        .and_then(|value| value.parse::<f64>().ok())
        .is_some_and(|actual| (actual - expected).abs() < 1e-9)
}

fn numeric_param_in(params: &BTreeMap<&str, &str>, name: &str, expected: &[f64]) -> bool {
    params
        .get(name)
        .and_then(|value| value.parse::<f64>().ok())
        .is_some_and(|actual| {
            expected
                .iter()
                .any(|candidate| (actual - candidate).abs() < 1e-9)
        })
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write as _};

    use super::{
        for_each_dbf_record, SequentialShapefileReader, SourceProjection, ZipShapefileReader,
    };
    use anyhow::bail;
    use shapefile::{
        dbase::{self, encoding::EncodingRs, FieldName, FieldValue},
        Point, Polygon, PolygonRing, ShapeWriter, Writer,
    };
    use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

    const KOREA_CENTRAL_BELT_2010: &str = concat!(
        r#"PROJCS["Korea_2000_Korea_Central_Belt_2010","#,
        r#"GEOGCS["GCS_Korea_2000",DATUM["D_Korea_2000","#,
        r#"SPHEROID["GRS_1980",6378137.0,298.257222101]],"#,
        r#"PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]],"#,
        r#"PROJECTION["Transverse_Mercator"],"#,
        r#"PARAMETER["False_Easting",200000.0],"#,
        r#"PARAMETER["False_Northing",600000.0],"#,
        r#"PARAMETER["Central_Meridian",127.0],"#, // public-repository-safety: reviewed-runtime-coordinate
        r#"PARAMETER["Scale_Factor",1.0],"#,
        r#"PARAMETER["Latitude_Of_Origin",38.0],UNIT["Meter",1.0]]"#,
    );

    /// The PRJ the 주소정보 전자지도 download ships beside its layers (`GRS80_UTMK.prj`, W61c).
    const UTM_K: &str = concat!(
        r#"PROJCS["PCS_ITRF2000_TM",GEOGCS["GCS_ITRF_2000",DATUM["D_ITRF_2000","#,
        r#"SPHEROID["GRS_1980",6378137.0,298.257222101]],PRIMEM["Greenwich",0.0],"#,
        r#"UNIT["Degree",0.0174532925199433]],PROJECTION["Transverse_Mercator"],"#,
        r#"PARAMETER["False_Easting",1000000.0],PARAMETER["False_Northing",2000000.0],"#,
        r#"PARAMETER["Central_Meridian",127.5],PARAMETER["Scale_Factor",0.9996],"#, // public-repository-safety: reviewed-runtime-coordinate
        r#"PARAMETER["Latitude_Of_Origin",38.0],UNIT["Meter",1.0]]"#,
    );

    #[test]
    fn utm_k_false_origin_maps_to_its_central_meridian() -> anyhow::Result<()> {
        let projection = SourceProjection::from_prj(UTM_K)?;
        let (longitude, latitude) = projection.to_epsg4326(1_000_000.0, 2_000_000.0)?;
        assert!((longitude - 127.5).abs() < 1e-8, "longitude={longitude}"); // public-repository-safety: reviewed-runtime-coordinate
        assert!((latitude - 38.0).abs() < 1e-8, "latitude={latitude}");
        let other_scale = UTM_K.replace("0.9996", "0.9999");
        assert!(SourceProjection::from_prj(&other_scale).is_err());
        Ok(())
    }

    #[test]
    fn points_and_polylines_become_point_and_multilinestring() -> anyhow::Result<()> {
        let projection = SourceProjection::from_prj(UTM_K)?;
        let point = super::shape_to_epsg4326_geojson(
            &projection,
            shapefile::Shape::Point(Point::new(1_000_000.0, 2_000_000.0)),
        )?;
        assert_eq!(point["type"], "Point");
        let line = super::shape_to_epsg4326_geojson(
            &projection,
            shapefile::Shape::Polyline(shapefile::Polyline::with_parts(vec![
                vec![
                    Point::new(1_000_000.0, 2_000_000.0),
                    Point::new(1_000_010.0, 2_000_010.0),
                ],
                vec![
                    Point::new(1_000_020.0, 2_000_020.0),
                    Point::new(1_000_030.0, 2_000_030.0),
                ],
            ])),
        )?;
        assert_eq!(line["type"], "MultiLineString");
        assert_eq!(line["coordinates"].as_array().map(Vec::len), Some(2));
        Ok(())
    }

    #[test]
    fn central_belt_false_origin_maps_to_declared_longitude_and_latitude() -> anyhow::Result<()> {
        let projection = SourceProjection::from_prj(KOREA_CENTRAL_BELT_2010)?;

        let (longitude, latitude) = projection.to_epsg4326(200_000.0, 600_000.0)?;

        assert!((longitude - 127.0).abs() < 1e-8, "longitude={longitude}"); // public-repository-safety: reviewed-runtime-coordinate
        assert!((latitude - 38.0).abs() < 1e-8, "latitude={latitude}");
        Ok(())
    }

    /// The same belt reaches us in two PRJ dialects. The OGC form renders its null datum shift as
    /// `0.0,0.0,...` and the ESRI form as `0,0,...`; comparing that text refused sixteen of 272
    /// national extracts over notation. Both must be accepted, and a real shift must still fail.
    #[test]
    fn ogc_dialect_null_datum_shift_is_accepted_and_a_real_shift_is_not() -> anyhow::Result<()> {
        const OGC_CENTRAL_BELT: &str = concat!(
            r#"PROJCS["Korea 2000 / Central Belt 2010", GEOGCS["Korea 2000", "#,
            r#"DATUM["Geocentric datum of Korea", "#,
            r#"SPHEROID["GRS 1980", 6378137.0, 298.257222101, AUTHORITY["EPSG","7019"]], "#,
            r#"TOWGS84[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0], AUTHORITY["EPSG","6737"]], "#,
            r#"PRIMEM["Greenwich", 0.0, AUTHORITY["EPSG","8901"]], "#,
            r#"UNIT["degree", 0.017453292519943295], "#,
            r#"AXIS["Geodetic longitude", EAST], AXIS["Geodetic latitude", NORTH]], "#,
            r#"PROJECTION["Transverse Mercator"], "#,
            r#"PARAMETER["central_meridian", 127.0], "#, // public-repository-safety: reviewed-runtime-coordinate
            r#"PARAMETER["latitude_of_origin", 38.0], "#,
            r#"PARAMETER["scale_factor", 1.0], "#,
            r#"PARAMETER["false_easting", 200000.0], "#,
            r#"PARAMETER["false_northing", 600000.0], "#,
            r#"UNIT["m", 1.0], AXIS["Easting", EAST], AXIS["Northing", NORTH]]"#,
        );
        SourceProjection::from_prj(OGC_CENTRAL_BELT)?;

        let shifted = OGC_CENTRAL_BELT.replace(
            "TOWGS84[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]",
            "TOWGS84[-146.43, 507.89, 681.46, 0.0, 0.0, 0.0, 0.0]",
        );
        assert!(
            SourceProjection::from_prj(&shifted).is_err(),
            "a non-null datum shift must still be refused"
        );
        Ok(())
    }

    #[test]
    fn null_datum_shift_is_read_as_numbers_not_text() {
        assert!(super::is_null_towgs84("0,0,0,0,0,0,0"));
        assert!(super::is_null_towgs84("0.0,0.0,0.0,0.0,0.0,0.0,0.0"));
        assert!(
            !super::is_null_towgs84("0,0,0,0,0,0"),
            "six terms is not the identity"
        );
        assert!(
            !super::is_null_towgs84("0,0,0,0,0,0,0,0"),
            "eight terms is not the identity"
        );
        assert!(
            !super::is_null_towgs84("0,0,1,0,0,0,0"),
            "a real shift is not the identity"
        );
        assert!(
            !super::is_null_towgs84("0,0,x,0,0,0,0"),
            "a non-number is not the identity"
        );
    }

    #[test]
    fn every_korea_2000_2010_belt_origin_is_accepted() -> anyhow::Result<()> {
        for central_meridian in super::SUPPORTED_CENTRAL_MERIDIANS {
            let prj = KOREA_CENTRAL_BELT_2010.replace(
                r#"PARAMETER["Central_Meridian",127.0]"#, // public-repository-safety: reviewed-runtime-coordinate
                &format!(r#"PARAMETER["Central_Meridian",{central_meridian:.1}]"#),
            );
            let projection = SourceProjection::from_prj(&prj)?;
            let (longitude, latitude) = projection.to_epsg4326(200_000.0, 600_000.0)?;

            assert!(
                (longitude - central_meridian).abs() < 1e-8,
                "central_meridian={central_meridian}, longitude={longitude}"
            );
            assert!((latitude - 38.0).abs() < 1e-8, "latitude={latitude}");
        }
        Ok(())
    }

    #[test]
    fn pyproj_golden_coordinates_guard_projection_regressions() -> anyhow::Result<()> {
        let projection = SourceProjection::from_prj(KOREA_CENTRAL_BELT_2010)?;
        let cases = [
            (
                392_496.179_031_357_87,
                410_159.621_975_078_36,
                129.142_145_037_217_6, // public-repository-safety: reviewed-runtime-coordinate
                36.270_233_874_260_01,
            ),
            (
                419_772.708_181_663_9,
                544_153.508_251_463_4,
                129.484_227_180_631_05, // public-repository-safety: reviewed-runtime-coordinate
                37.470_716_064_375_72,
            ),
            (
                406_134.443_606_510_9,
                477_156.565_113_270_9,
                129.311_726_799_184_44, // public-repository-safety: reviewed-runtime-coordinate
                36.870_672_528_988_02,
            ),
        ];
        for (easting, northing, expected_longitude, expected_latitude) in cases {
            let (longitude, latitude) = projection.to_epsg4326(easting, northing)?;

            assert!((longitude - expected_longitude).abs() < 8e-9);
            assert!((latitude - expected_latitude).abs() < 8e-9);
        }
        Ok(())
    }

    #[test]
    fn geographic_or_unrecognized_prj_is_rejected() -> anyhow::Result<()> {
        let Err(error) = SourceProjection::from_prj(
            r#"GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563]]]"#,
        ) else {
            bail!("a non-belt CRS must fail closed");
        };

        assert!(error.to_string().contains("supported Korea 2000 2010 belt"));
        Ok(())
    }

    #[test]
    fn zipped_dataset_uses_cpg_and_visits_shape_record_pairs_incrementally() -> anyhow::Result<()> {
        let bytes = fixture_zip("EUC-KR", KOREA_CENTRAL_BELT_2010)?;
        let mut reader = ZipShapefileReader::new(Cursor::new(bytes))?;
        assert_eq!(reader.metadata().dataset_name, "parcel");
        assert_eq!(reader.metadata().cpg_label, "EUC-KR");
        assert_eq!(
            reader.metadata().source_crs_name,
            "Korea_2000_Korea_Central_Belt_2010"
        );

        let mut seen = Vec::new();
        let feature_count = reader.for_each_feature(|feature| {
            seen.push((
                feature.required_text("PNU")?.to_owned(),
                feature.required_text("JIBUN")?.to_owned(),
                feature.geometry().clone(),
            ));
            Ok(())
        })?;

        assert_eq!(feature_count, 2);
        assert_eq!(seen[0].0, "9999938029105800001");
        assert_eq!(seen[0].1, "산 580-1");
        assert_eq!(seen[0].2["type"], "MultiPolygon");
        let first = &seen[0].2["coordinates"][0][0][0];
        assert!((first[0].as_f64().unwrap_or_default() - 127.0).abs() < 1e-8); // public-repository-safety: reviewed-runtime-coordinate
        assert!((first[1].as_f64().unwrap_or_default() - 38.0).abs() < 1e-8);
        assert_eq!(seen[1].0, "9999938029105810000");
        Ok(())
    }

    #[test]
    fn sequential_dataset_needs_only_forward_readers_and_no_shx() -> anyhow::Result<()> {
        let (shp, _shx, dbf) = fixture_members()?;
        let mut reader = SequentialShapefileReader::new(
            ReadOnly::new(shp),
            ReadOnly::new(dbf),
            "parcel",
            KOREA_CENTRAL_BELT_2010,
            "EUC-KR",
        )?;

        assert_eq!(reader.metadata().dataset_name, "parcel");
        assert_eq!(reader.metadata().dbf_record_count, 2);
        let mut pnus = Vec::new();
        let feature_count = reader.for_each_feature(|feature| {
            pnus.push(feature.required_text("PNU")?.to_owned());
            Ok(())
        })?;

        assert_eq!(feature_count, 2);
        assert_eq!(pnus, ["9999938029105800001", "9999938029105810000"]);
        Ok(())
    }

    #[test]
    fn unknown_cpg_fails_instead_of_guessing() -> anyhow::Result<()> {
        let bytes = fixture_zip("NOT-A-REAL-CODEPAGE", KOREA_CENTRAL_BELT_2010)?;
        let Err(error) = ZipShapefileReader::new(Cursor::new(bytes)) else {
            bail!("unknown CPG must fail closed");
        };

        assert!(error.to_string().contains("unsupported CPG encoding label"));
        Ok(())
    }

    #[test]
    fn a_cst_member_names_the_encoding_when_there_is_no_cpg() -> anyhow::Result<()> {
        // The 읍면동 boundary ZIPs (dataset 30603) carry `EUC-KR` in a `.cst` and no `.cpg`.
        let bytes = fixture_zip_with("cst", "EUC-KR", KOREA_CENTRAL_BELT_2010)?;
        let mut reader = ZipShapefileReader::new(Cursor::new(bytes))?;
        assert_eq!(reader.metadata().cpg_label, "EUC-KR");
        let mut jibun = Vec::new();
        reader.for_each_feature(|feature| {
            jibun.push(feature.required_text("JIBUN")?.to_owned());
            Ok(())
        })?;
        assert_eq!(jibun, ["산 580-1", "581"]);
        Ok(())
    }

    fn fixture_zip(cpg: &str, prj: &str) -> anyhow::Result<Vec<u8>> {
        fixture_zip_with("cpg", cpg, prj)
    }

    fn fixture_zip_with(encoding_member: &str, cpg: &str, prj: &str) -> anyhow::Result<Vec<u8>> {
        let (shp, shx, dbf) = fixture_members()?;
        let encoding_name = format!("parcel.{encoding_member}");

        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        for (name, bytes) in [
            ("parcel.shp", shp),
            ("parcel.shx", shx),
            ("parcel.dbf", dbf),
            ("parcel.prj", prj.as_bytes().to_vec()),
            (encoding_name.as_str(), cpg.as_bytes().to_vec()),
        ] {
            zip.start_file(name, options)?;
            zip.write_all(&bytes)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn fixture_members() -> anyhow::Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
        let mut shp = Cursor::new(Vec::new());
        let mut shx = Cursor::new(Vec::new());
        let mut dbf = Cursor::new(Vec::new());
        {
            let shape_writer = ShapeWriter::with_shx(&mut shp, &mut shx);
            let dbase_writer =
                dbase::TableWriterBuilder::with_encoding(EncodingRs::from(encoding_rs::EUC_KR))
                    .add_character_field(
                        FieldName::try_from("PNU").map_err(|error| anyhow::anyhow!(error))?,
                        19,
                    )
                    .add_character_field(
                        FieldName::try_from("JIBUN").map_err(|error| anyhow::anyhow!(error))?,
                        100,
                    )
                    .build_with_dest(&mut dbf);
            let mut writer = Writer::new(shape_writer, dbase_writer);
            writer.write_shape_and_record(
                &square(200_000.0, 600_000.0),
                &record("9999938029105800001", "산 580-1"),
            )?;
            writer.write_shape_and_record(
                &square(200_100.0, 600_100.0),
                &record("9999938029105810000", "581"),
            )?;
        }
        Ok((shp.into_inner(), shx.into_inner(), dbf.into_inner()))
    }

    struct ReadOnly {
        inner: Cursor<Vec<u8>>,
    }

    impl ReadOnly {
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                inner: Cursor::new(bytes),
            }
        }
    }

    impl Read for ReadOnly {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            self.inner.read(buffer)
        }
    }

    fn square(min_x: f64, min_y: f64) -> Polygon {
        Polygon::new(PolygonRing::Outer(vec![
            Point::new(min_x, min_y),
            Point::new(min_x, min_y + 10.0),
            Point::new(min_x + 10.0, min_y + 10.0),
            Point::new(min_x + 10.0, min_y),
            Point::new(min_x, min_y),
        ]))
    }

    #[test]
    fn a_dbf_alone_yields_its_records_in_order() -> anyhow::Result<()> {
        let (_, _, dbf) = fixture_members()?;
        let mut seen = Vec::new();
        let count = for_each_dbf_record(dbf.as_slice(), "EUC-KR", |row| {
            seen.push((row["PNU"].clone(), row["JIBUN"].clone()));
            Ok(())
        })?;
        assert_eq!(count, 2);
        assert_eq!(
            seen,
            [
                (
                    serde_json::json!("9999938029105800001"),
                    serde_json::json!("산 580-1")
                ),
                (
                    serde_json::json!("9999938029105810000"),
                    serde_json::json!("581")
                ),
            ]
        );
        Ok(())
    }

    fn record(pnu: &str, jibun: &str) -> dbase::Record {
        let mut record = dbase::Record::default();
        record.insert(
            "PNU".to_owned(),
            FieldValue::Character(Some(pnu.to_owned())),
        );
        record.insert(
            "JIBUN".to_owned(),
            FieldValue::Character(Some(jibun.to_owned())),
        );
        record
    }
}
