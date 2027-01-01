//! How much memory and time the comparison before a switch takes. This file is not landed.
//!
//! usage: measure <rows' directory> <store's directory> <build|switch> <release> <ms of a read>

use std::collections::BTreeMap;
use std::future::ready;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use bytes::Bytes;
use foundation_serving_files::customer::Service;
use foundation_serving_files::shape::{Built, Name, Section, EDITION_KEY};
use foundation_serving_files::write::{Cut, Part, Release, Store, Writer};
use foundation_serving_files::read;
use tokio::task::spawn_blocking;

const TABLE: &str = "gold.registry";
const KINDS: [&str; 3] = ["parcel", "parcel-number", "parcel-id"];

/// A store on the disk that answers as late as S3 does.
struct Disk {
    root: PathBuf,
    after: Duration,
    gets: AtomicU64,
    got: AtomicU64,
}

impl read::Store for &'static Disk {
    async fn read(&self, key: &str, range: Option<Range<u64>>) -> anyhow::Result<Bytes> {
        let path = self.root.join(key);
        tokio::time::sleep(self.after).await;
        let bytes = spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
            let Some(range) = range else {
                return Ok(std::fs::read(path)?);
            };
            let mut file = std::fs::File::open(path)?;
            file.seek(SeekFrom::Start(range.start))?;
            let mut bytes = vec![0; usize::try_from(range.end - range.start)?];
            file.read_exact(&mut bytes)?;
            Ok(bytes)
        })
        .await??;
        self.gets.fetch_add(1, Ordering::Relaxed);
        self.got.fetch_add(u64::try_from(bytes.len())?, Ordering::Relaxed);
        Ok(bytes.into())
    }
}

impl Store for &'static Disk {
    async fn put(&self, key: &str, bytes: Bytes) -> anyhow::Result<()> {
        let path = self.root.join(key);
        spawn_blocking(move || {
            std::fs::create_dir_all(path.parent().context("no directory")?)?;
            Ok(std::fs::write(path, bytes)?)
        })
        .await?
    }

    async fn put_file(&self, _: &str, _: &Path) -> anyhow::Result<()> {
        anyhow::bail!("no whole file is put")
    }

    async fn pointer(&self) -> anyhow::Result<Option<(Bytes, String)>> {
        let path = self.root.join(EDITION_KEY);
        if !path.exists() {
            return Ok(None);
        }
        let bytes = std::fs::read(path)?;
        let version = Name::of(&bytes, "").sha256;
        Ok(Some((bytes.into(), version)))
    }

    async fn move_pointer(&self, bytes: Bytes, held: Option<&str>) -> anyhow::Result<bool> {
        let now = self.pointer().await?.map(|(_, version)| version);
        if now.as_deref() != held {
            return Ok(false);
        }
        std::fs::create_dir_all(self.root.join(EDITION_KEY).parent().context("no directory")?)?;
        std::fs::write(self.root.join(EDITION_KEY), bytes)?;
        Ok(true)
    }
}

/// A service nobody asks.
struct Nobody;

impl Service for Nobody {
    async fn opens(&self, _: &str) -> anyhow::Result<bool> {
        Ok(true)
    }

    async fn ask(&self, _: &str, _: &str) -> anyhow::Result<Option<Bytes>> {
        anyhow::bail!("nobody is asked")
    }
}

/// What the kernel says of this program: `VmHWM` is the most memory it ever had, in KB.
fn status(name: &str) -> anyhow::Result<u64> {
    let status = std::fs::read_to_string("/proc/self/status")?;
    let line = status.lines().find(|line| line.starts_with(name)).context("no such line")?;
    let number: String = line.chars().filter(char::is_ascii_digit).collect();
    Ok(number.parse()?)
}

/// The seconds of CPU so far.
fn cpu() -> anyhow::Result<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat")?;
    let after_name = stat.rsplit(')').next().context("no name")?;
    let ticks = after_name.split_whitespace().skip(11).take(2);
    let ticks = ticks.map(str::parse::<u64>).sum::<Result<u64, _>>()?;
    Ok(ticks / 100)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [rows, store, what, release, read_ms] = &arguments[..] else {
        anyhow::bail!("rows, store, what, release, read");
    };
    let disk: &'static Disk = Box::leak(Box::new(Disk {
        root: store.into(),
        after: Duration::from_millis(read_ms.parse()?),
        gets: AtomicU64::new(0),
        got: AtomicU64::new(0),
    }));
    let source = Section { every_parcel: true, ..Section::default() };
    let sections = BTreeMap::from([("place".to_owned(), source.clone())]);
    let part = |section: &str, file: String| -> anyhow::Result<Part> {
        Ok(Part {
            section: section.to_owned(),
            whole: true,
            rows: PathBuf::from(rows).join(format!("{release}-{file}.parquet")),
            built: Built {
                tables: BTreeMap::from([(TABLE.to_owned(), release.parse()?)]),
                version: "1".to_owned(),
                ..Built::default()
            },
        })
    };
    let writer = Writer::new(disk, format!("run{release}"));
    let began = Instant::now();
    let said = if what == "build" {
        for sido in 11..28 {
            let sido = sido.to_string();
            let held = writer.held(release, KINDS[0]).await?;
            writer.documents(&held, &sido, &sections, vec![part("place", format!("place-{sido}"))?]).await?;
            let held = writer.held(release, KINDS[1]).await?;
            let cut = Cut { group: 10, rows_a_block: 256 };
            writer.rows(&held, &sido, cut, &source, part(KINDS[1], format!("number-{sido}"))?).await?;
        }
        let held = writer.held(release, KINDS[2]).await?;
        let cut = Cut { group: 2, rows_a_block: 256 };
        writer.rows(&held, "", cut, &source, part(KINDS[2], "id-".to_owned())?).await?;
        "built".to_owned()
    } else {
        let standing = std::fs::read_to_string(PathBuf::from(rows).join("standing.txt"))?;
        let standing: BTreeMap<String, u64> = standing
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(sido, count)| Ok((sido.to_owned(), count.parse()?)))
            .collect::<anyhow::Result<_>>()?;
        let asked = Release {
            edition: release,
            table: TABLE,
            snapshot: release.parse()?,
            datasets: &KINDS,
            unasked: &KINDS,
            rehearsal: false,
        };
        let found = writer.switch(&asked, ready(Ok(standing)), &Nobody).await?;
        let found = format!("{found:?}");
        found.chars().take(160).collect()
    };
    println!(
        "measured {what} {release}, read {read_ms} ms, {} cores: {:.1} s, CPU {} s, at most {} MB of memory; {} reads of {} MB; {said}",
        std::thread::available_parallelism()?,
        began.elapsed().as_secs_f64(),
        cpu()?,
        status("VmHWM")? / 1024,
        disk.gets.load(Ordering::Relaxed),
        disk.got.load(Ordering::Relaxed) / 1_000_000,
    );
    Ok(())
}
