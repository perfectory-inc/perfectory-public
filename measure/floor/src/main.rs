//! What an answer of the data API costs when the rows it needs are read once and written out: sorted Arrow blocks read one
//! at a time by the first key of each, and the small tables in memory. usage: floor <blocks directory> <asks.json> <times>
use std::{fs::File, hint::black_box, os::unix::fs::FileExt, path::Path, sync::Arc, time::Instant};

use arrow::{
    array::{
        Array, BooleanArray, FixedSizeBinaryArray, Float64Array, Int32Array, Int64Array,
        RecordBatch, StringArray,
    },
    buffer::Buffer,
    ipc::{
        convert::try_fb_to_schema,
        reader::{read_footer_length, FileDecoder},
        root_as_footer, Block,
    },
};
use serde::{Deserialize, Serialize};

type Any<T> = Result<T, Box<dyn std::error::Error>>;

/// A file of blocks sorted by a key, of which memory holds where each lies and its first key.
struct Blocks {
    file: File,
    decoder: FileDecoder,
    blocks: Vec<Block>,
    first: Vec<Vec<u8>>,
}

impl Blocks {
    fn open(dir: &Path, name: &str, hex: bool) -> Any<Self> {
        let file = File::open(dir.join(format!("{name}.arrow")))?;
        let end = file.metadata()?.len() - 10;
        let mut tail = [0; 10];
        file.read_exact_at(&mut tail, end)?;
        let mut held = vec![0; read_footer_length(tail)?];
        file.read_exact_at(&mut held, end - held.len() as u64)?;
        let footer = root_as_footer(&held).map_err(|error| error.to_string())?;
        let schema = try_fb_to_schema(footer.schema().ok_or("no schema")?)?;
        let decoder = FileDecoder::new(Arc::new(schema), footer.version());
        let blocks = footer
            .recordBatches()
            .ok_or("no blocks")?
            .iter()
            .copied()
            .collect::<Vec<_>>();
        let first = std::fs::read_to_string(dir.join(format!("{name}.keys")))?
            .lines()
            .map(|key| {
                if hex {
                    unhex(key)
                } else {
                    key.as_bytes().to_vec()
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(first.len(), blocks.len());
        Ok(Self {
            file,
            decoder,
            blocks,
            first,
        })
    }

    /// The first block that can hold `key`.
    fn at(&self, key: &[u8]) -> usize {
        self.first
            .partition_point(|first| first.as_slice() < key)
            .saturating_sub(1)
    }

    fn read(&self, nth: usize) -> Any<RecordBatch> {
        let block = &self.blocks[nth];
        let mut bytes = vec![0; block.metaDataLength() as usize + block.bodyLength() as usize];
        self.file.read_exact_at(&mut bytes, block.offset() as u64)?;
        Ok(self
            .decoder
            .read_record_batch(block, &Buffer::from_vec(bytes))?
            .ok_or("no block")?)
    }

    /// Calls `each` with the block and row of every row from `from` on whose key `holds`: the next block too when it goes on.
    fn rows(
        &self,
        from: &[u8],
        key: impl Fn(&RecordBatch, usize) -> Vec<u8>,
        holds: impl Fn(&[u8]) -> bool,
        mut each: impl FnMut(&RecordBatch, usize),
    ) -> Any<()> {
        for nth in self.at(from)..self.blocks.len() {
            let batch = self.read(nth)?;
            let (mut low, mut high) = (0, batch.num_rows());
            while low < high {
                let middle = (low + high) / 2;
                if key(&batch, middle).as_slice() < from {
                    low = middle + 1
                } else {
                    high = middle
                }
            }
            let mut row = low;
            while row < batch.num_rows() && holds(&key(&batch, row)) {
                each(&batch, row);
                row += 1;
            }
            if row < batch.num_rows() {
                return Ok(());
            }
        }
        Ok(())
    }
}

fn unhex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text
        .bytes()
        .filter(|byte| *byte != b'-')
        .map(|byte| (byte as char).to_digit(16).unwrap_or(0) as u8)
        .collect();
    digits.chunks(2).map(|two| two[0] << 4 | two[1]).collect()
}

fn uuid(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(36);
    for (at, byte) in bytes.iter().enumerate() {
        if matches!(at, 4 | 6 | 8 | 10) {
            text.push('-')
        }
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
    }
    text
}

fn column<'a, T: 'static>(batch: &'a RecordBatch, name: &str) -> &'a T {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref())
        .unwrap_or_else(|| panic!("no {name}"))
}
fn text(batch: &RecordBatch, name: &str, row: usize) -> Option<String> {
    let held: &StringArray = column(batch, name);
    held.is_valid(row).then(|| held.value(row).to_owned())
}
fn id(batch: &RecordBatch, name: &str, row: usize) -> Option<String> {
    let held: &FixedSizeBinaryArray = column(batch, name);
    held.is_valid(row).then(|| uuid(held.value(row)))
}
fn id_key(batch: &RecordBatch, row: usize) -> Vec<u8> {
    column::<FixedSizeBinaryArray>(batch, "place_id")
        .value(row)
        .to_vec()
}
fn pnu_key(batch: &RecordBatch, row: usize) -> Vec<u8> {
    column::<StringArray>(batch, "pnu")
        .value(row)
        .as_bytes()
        .to_vec()
}

#[derive(Serialize, Default)]
struct Place {
    place_id: String,
    unit: String,
    scope: String,
    status: String,
    current_code: Option<String>,
    redirect_to: Option<String>,
    now_at: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
    enclosing_complex_id: Option<String>,
    history: Vec<Version>,
}
#[derive(Serialize)]
struct Version {
    version_seq: i64,
    status: Option<String>,
    code: Option<String>,
    redirect_to: Option<String>,
    release_id: Option<String>,
    published_at: Option<String>,
    removed: bool,
}

/// What the questions are made of, and the small tables a service holds whole.
#[derive(Deserialize)]
struct Asks {
    parcels: Vec<Parcel>,
    ended: Vec<String>,
    regions: Vec<Region>,
    edges: Vec<(String, f64, f64, f64, f64)>,
    facilities: Vec<(String, String, String, f64, f64)>,
    stores: Vec<(f64, f64, i64)>,
    roads: Vec<(String, String, i32)>,
}
#[derive(Deserialize)]
struct Parcel {
    pnu: String,
    place_id: String,
}
#[derive(Deserialize, Serialize, Clone)]
struct Region {
    code: String,
    name: String,
    full_name: String,
    lat: f64,
    lon: f64,
}

struct Tables {
    place: Blocks,
    version: Blocks,
    number: Blocks,
    point: Blocks,
    road: Blocks,
    complexes: Vec<Complex>,
}
struct Complex {
    id: String,
    south: f64,
    north: f64,
    edges: Vec<(f64, f64, f64, f64)>,
}

impl Tables {
    fn complex_of(&self, lon: f64, lat: f64) -> Option<String> {
        let mut inside = self.complexes.iter().filter(|complex| {
            complex.south <= lat
                && lat < complex.north
                && complex
                    .edges
                    .iter()
                    .filter(|(x1, y1, x2, y2)| {
                        *y1 <= lat && *y2 > lat && x1 + (lat - y1) / (y2 - y1) * (x2 - x1) > lon
                    })
                    .count()
                    % 2
                    == 1
        });
        let one = inside.next()?;
        inside.next().is_none().then(|| one.id.clone())
    }

    /// The place's current row, with its point when it is a parcel standing now.
    fn standing(&self, key: &[u8]) -> Any<Option<Place>> {
        let mut found = None;
        self.place.rows(
            key,
            id_key,
            |held| held == key,
            |batch, row| {
                found.get_or_insert_with(|| Place {
                    place_id: uuid(key),
                    unit: text(batch, "unit", row).unwrap_or_default(),
                    scope: text(batch, "scope", row).unwrap_or_default(),
                    status: text(batch, "status", row).unwrap_or_default(),
                    current_code: text(batch, "current_code", row),
                    redirect_to: id(batch, "redirect_to", row),
                    now_at: id(batch, "now_at", row),
                    ..Place::default()
                });
            },
        )?;
        let Some(mut place) = found else {
            return Ok(None);
        };
        if let Some(pnu) = place
            .current_code
            .clone()
            .filter(|_| place.status == "current")
        {
            let key = pnu.as_bytes();
            self.point.rows(
                key,
                pnu_key,
                |held| held == key,
                |batch, row| {
                    place.lat = Some(column::<Float64Array>(batch, "lat").value(row));
                    place.lon = Some(column::<Float64Array>(batch, "lon").value(row));
                },
            )?;
            place.now_at = Some(place.place_id.clone());
        }
        Ok(Some(place))
    }

    fn place(&self, key: &[u8]) -> Any<Vec<u8>> {
        let mut place = self.standing(key)?.ok_or("no place")?;
        place.enclosing_complex_id = place
            .lon
            .zip(place.lat)
            .and_then(|(lon, lat)| self.complex_of(lon, lat));
        self.version.rows(
            key,
            id_key,
            |held| held == key,
            |batch, row| {
                place.history.push(Version {
                    version_seq: column::<Int64Array>(batch, "version_seq").value(row),
                    status: text(batch, "status", row),
                    code: text(batch, "current_code", row),
                    redirect_to: id(batch, "redirect_to", row),
                    release_id: text(batch, "release_id", row),
                    published_at: text(batch, "published_at", row),
                    removed: column::<BooleanArray>(batch, "removed").value(row),
                });
            },
        )?;
        Ok(serde_json::to_vec(&place)?)
    }

    /// The places of the numbers that begin with `prefix`.
    fn numbers(&self, prefix: &str, most: usize, found: &mut Vec<(String, String)>) -> Any<()> {
        self.number.rows(
            prefix.as_bytes(),
            pnu_key,
            |held| held.starts_with(prefix.as_bytes()),
            |batch, row| {
                if found.len() < most {
                    found.push((
                        text(batch, "pnu", row).unwrap_or_default(),
                        id(batch, "place_id", row).unwrap_or_default(),
                    ));
                }
            },
        )
    }
}

fn cpu() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the one out pointer is a live timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut time) };
    time.tv_sec as f64 * 1e3 + time.tv_nsec as f64 / 1e6
}

fn measure(name: &str, times: usize, mut ask: impl FnMut(usize) -> Any<usize>) -> Any<()> {
    // The files' pages are out of memory the first time, in it the second.
    let mut said = Vec::new();
    for turn in 0..2 {
        if turn == 0 {
            std::process::Command::new("sudo")
                .args(["sh", "-c", "echo 3 > /proc/sys/vm/drop_caches"])
                .status()?;
        }
        let (before, at, mut bytes) = (cpu(), Instant::now(), 0);
        for nth in 0..times {
            bytes += ask(nth)?;
        }
        said.push((
            ((cpu() - before) / times as f64),
            at.elapsed().as_secs_f64() * 1e3 / times as f64,
            bytes / times,
        ));
    }
    println!(
        "| {name} | {:.3} | {:.3} | {:.3} | {:.3} | {} |",
        said[0].0, said[0].1, said[1].0, said[1].1, said[1].2
    );
    Ok(())
}

fn main() -> Any<()> {
    let args: Vec<String> = std::env::args().collect();
    let (dir, times) = (Path::new(&args[1]), args[3].parse::<usize>()?);
    let asks: Asks = serde_json::from_slice(&std::fs::read(&args[2])?)?;
    let at = Instant::now();
    let mut complexes: Vec<Complex> = Vec::new();
    for (name, x1, y1, x2, y2) in &asks.edges {
        if complexes.last().is_none_or(|last| last.id != *name) {
            complexes.push(Complex {
                id: name.clone(),
                south: *y1,
                north: *y2,
                edges: Vec::new(),
            });
        }
        let Some(last) = complexes.last_mut() else {
            continue;
        };
        last.south = last.south.min(*y1);
        last.north = last.north.max(*y2);
        last.edges.push((*x1, *y1, *x2, *y2));
    }
    let tables = Tables {
        place: Blocks::open(dir, "place", true)?,
        version: Blocks::open(dir, "version", true)?,
        number: Blocks::open(dir, "number", false)?,
        point: Blocks::open(dir, "point", false)?,
        road: Blocks::open(dir, "road", false)?,
        complexes,
    };
    println!("opened in {:.0} ms", at.elapsed().as_secs_f64() * 1e3);
    let parcel = |nth: usize| &asks.parcels[nth * 7919 % asks.parcels.len()];
    println!("| what is read and written | CPU ms, pages out | wait ms | CPU ms, pages in | wait ms | bytes |\n|---|---|---|---|---|---|");
    measure("one block of the numbers, decoded", times, |nth| {
        Ok(tables
            .number
            .read(nth * 7919 % tables.number.blocks.len())?
            .num_rows())
    })?;
    measure("one block of the places, decoded", times, |nth| {
        Ok(tables
            .place
            .read(nth * 7919 % tables.place.blocks.len())?
            .num_rows())
    })?;
    measure("places/{id}, standing", times, |nth| {
        Ok(tables.place(&unhex(&parcel(nth).place_id))?.len())
    })?;
    measure("places/{id}, ended", times, |nth| {
        Ok(tables
            .place(&unhex(&asks.ended[nth % asks.ended.len()]))?
            .len())
    })?;
    measure("places:lookup", times, |nth| {
        let mut found = Vec::new();
        tables.numbers(&parcel(nth).pnu, 1, &mut found)?;
        Ok(found.first().map_or(0, |(_, place)| place.len()))
    })?;
    measure("nearby (the point, then memory)", times, |nth| {
        let place = tables
            .standing(&unhex(&parcel(nth).place_id))?
            .ok_or("no place")?;
        let (lat, lon) = (place.lat.ok_or("no point")?, place.lon.ok_or("no point")?);
        let across = 111_320.0 * lat.to_radians().cos();
        let mut nearest: Vec<(&str, f64, usize)> = Vec::new();
        for (row, (kind, _, _, y, x)) in asks.facilities.iter().enumerate() {
            let far = (111_000.0 * (y - lat)).powi(2) + (across * (x - lon)).powi(2);
            match nearest.iter_mut().find(|(held, ..)| held == kind) {
                Some(held) if held.1 > far => (held.1, held.2) = (far, row),
                Some(_) => {}
                None => nearest.push((kind, far, row)),
            }
        }
        let reach = 1_000.0;
        let from = asks
            .stores
            .partition_point(|store| store.0 < lat - reach / 111_000.0);
        let stores: i64 = asks.stores[from..]
            .iter()
            .take_while(|store| store.0 <= lat + reach / 111_000.0)
            .filter(|store| {
                (111_000.0 * (store.0 - lat)).powi(2) + (across * (store.1 - lon)).powi(2)
                    <= reach * reach
            })
            .map(|store| store.2)
            .sum();
        let said: Vec<_> = nearest.iter().map(|(kind, far, row)| serde_json::json!({"kind": kind, "name": asks.facilities[*row].1, "detail": asks.facilities[*row].2, "distance_m": far.sqrt().round()})).collect();
        Ok(serde_json::to_vec(&serde_json::json!({"facilities": said, "stores": stores}))?.len())
    })?;
    for lands in [1_usize, 4, 61] {
        measure(
            &format!("building-sites of {lands} (their numbers alone)"),
            times / lands.min(8),
            |nth| {
                let of = parcel(nth);
                let main: usize = of.pnu[11..15].parse()?;
                let mut found = Vec::new();
                for land in 0..lands {
                    tables.numbers(
                        &format!(
                            "{}{:04}{:04}",
                            &of.pnu[..11],
                            1 + (main - 1 + land / 4) % 570,
                            land % 4
                        ),
                        found.len() + 1,
                        &mut found,
                    )?;
                }
                Ok(serde_json::to_vec(&found)?.len())
            },
        )?;
    }
    measure("regions, the 시·도", times, |_| {
        let held: Vec<&Region> = asks
            .regions
            .iter()
            .filter(|region| region.code.ends_with("00000000"))
            .collect();
        Ok(serde_json::to_vec(&held)?.len())
    })?;
    measure("regions, of one parent", times, |nth| {
        let parent = &parcel(nth).pnu[..5];
        let from = asks
            .regions
            .partition_point(|region| region.code.as_str() < parent);
        let held: Vec<&Region> = asks.regions[from..]
            .iter()
            .take_while(|region| region.code.starts_with(parent))
            .filter(|region| region.code.ends_with("00") && !region.code.ends_with("00000"))
            .collect();
        Ok(serde_json::to_vec(&held)?.len())
    })?;
    measure("regions:lookup, 200 codes", times, |nth| {
        let held: Vec<&Region> = (0..200)
            .filter_map(|code| {
                let asked = &parcel(nth * 200 + code).pnu[..10];
                asks.regions
                    .binary_search_by(|region| region.code.as_str().cmp(asked))
                    .ok()
                    .map(|at| &asks.regions[at])
            })
            .collect();
        Ok(serde_json::to_vec(&held)?.len())
    })?;
    measure("search: one lot in five 동", times, |nth| {
        let mut found = Vec::new();
        for dong in 0..5 {
            let of = parcel(nth * 5 + dong);
            tables.numbers(&of.pnu[..15], found.len() + 4, &mut found)?;
        }
        Ok(serde_json::to_vec(&found)?.len())
    })?;
    measure("search: a building on eight roads", times, |nth| {
        let mut found = Vec::new();
        for road in 0..8 {
            let (name, sigungu, main) = &asks.roads[(nth * 8 + road) * 7919 % asks.roads.len()];
            let key = format!("{name}\t{sigungu}");
            let of = |batch: &RecordBatch, row: usize| {
                [
                    column::<StringArray>(batch, "road_name").value(row),
                    "\t",
                    column::<StringArray>(batch, "sigungu").value(row),
                ]
                .concat()
                .into_bytes()
            };
            tables.road.rows(
                key.as_bytes(),
                of,
                |held| held == key.as_bytes(),
                |batch, row| {
                    if column::<Int32Array>(batch, "main_no").value(row) == *main
                        && found.len() < 20
                    {
                        found.push((text(batch, "pnu", row), id(batch, "place_id", row)));
                    }
                },
            )?;
        }
        Ok(serde_json::to_vec(&found)?.len())
    })?;
    black_box(&tables);
    let held = std::fs::read_to_string("/proc/self/status")?;
    println!(
        "{}",
        held.lines()
            .filter(|line| line.starts_with("VmHWM") || line.starts_with("RssAnon"))
            .collect::<Vec<_>>()
            .join("; ")
    );
    Ok(())
}
