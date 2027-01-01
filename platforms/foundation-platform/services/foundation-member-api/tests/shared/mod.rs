//! Synthetic papers for the tests: pages drawn letter by letter at any angle, a reader that says only what their pixels
//! still show, a store of papers, a mailbox, the erasure ledger and the members' keys in memory.
#![allow(dead_code, reason = "each test file takes what it needs")]

pub mod claims;
pub mod rows;
pub mod service;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, TimeDelta, Utc};
use foundation_member_api::{
    erasure::{ErasureLedger, Record, Step},
    inquiry::{Mail, Mailbox},
    papers::{
        open::{self, Opener},
        reader::{TextReader, Word},
        rows::width,
        Area, PaperStore, Papers,
    },
    vault::MemberKeys,
};
use foundation_shared_kernel::MemberId;
use image::{Rgb, RgbImage};

/// Papers kept in `store`, read by `reader` and opened by the service's own program.
pub fn papers(store: Arc<dyn PaperStore>, reader: Arc<dyn TextReader>) -> Papers {
    Papers {
        store,
        opener: Opener::new(env!("CARGO_BIN_EXE_foundation-member-api").into()),
        reader,
        confidence_floor: 90.0,
    }
}

/// A synthetic photo `width` by `height` pixels, as a JPEG.
pub fn photo(width: u32, height: u32) -> anyhow::Result<Vec<u8>> {
    open::jpeg(&image::RgbImage::new(width, height))
}

/// The camera a synthetic photo names, and the latitude it was taken at: 11, 22 and 33 over 1.
const CAMERA: &[u8] = b"SYNTHCAM\0\0";
const TAKEN_AT: &[u8] = b"\0\0\0\x0b\0\0\0\x01\0\0\0\x16\0\0\0\x01\0\0\0\x21\0\0\0\x01";

/// A synthetic photo as a phone held upright writes it: 600 by 300 pixels lying down, light where its top is, with the
/// EXIF orientation that says to turn it (6), the camera and where it was taken.
pub fn photo_held_upright() -> anyhow::Result<Vec<u8>> {
    let lying = RgbImage::from_fn(600, 300, |x, _| Rgb([if x < 300 { 250 } else { 5 }; 3]));
    let lying = open::jpeg(&lying)?;
    Ok([
        &lying[..2],
        b"\xff\xe1\0\x7aExif\0\0MM\0\x2a\0\0\0\x08\0\x03",
        b"\x01\x0f\0\x02\0\0\0\x0a\0\0\0\x32",
        b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0",
        b"\x88\x25\0\x04\0\0\0\x01\0\0\0\x3c\0\0\0\0",
        CAMERA,
        b"\0\x02\0\x01\0\x02\0\0\0\x02N\0\0\0",
        b"\0\x02\0\x05\0\0\0\x03\0\0\0\x5a\0\0\0\0",
        TAKEN_AT,
        &lying[2..],
    ]
    .concat())
}

/// Whether `file` says with what or where it was taken.
pub fn says_where(file: &[u8]) -> bool {
    [b"Exif".as_slice(), CAMERA, TAKEN_AT]
        .iter()
        .any(|told| file.windows(told.len()).any(|at| at == *told))
}

/// Whether `file`, a picture drawn of [`photo_held_upright`], has its light half on top.
pub fn stands_upright(file: &[u8]) -> anyhow::Result<bool> {
    let drawn = open::pixels(file)?;
    let (middle, last) = (drawn.width() / 2, drawn.height() - 1);
    Ok(drawn.get_pixel(middle, 0)[0] > 200 && drawn.get_pixel(middle, last)[0] < 50)
}

/// A reader nothing is read with.
pub struct NoReader;

#[async_trait]
impl TextReader for NoReader {
    async fn words(&self, _: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
        anyhow::bail!("nothing is read here")
    }
}

/// The words of a page that says `rows`, one under another: each letter as wide as it is printed, each space of a row
/// its own, so that more of them start a column.
pub fn words(rows: &[&str]) -> Vec<Word> {
    (0_u8..)
        .zip(rows)
        .flat_map(|(at, row)| {
            let top = f32::from(at).mul_add(0.03, 0.1);
            let mut left = 0.1;
            let mut words = Vec::new();
            for part in row.split(' ') {
                let right = part.chars().map(width).sum::<f32>().mul_add(0.009, left);
                if !part.is_empty() {
                    words.push(Word {
                        text: part.to_owned(),
                        confidence: 99.0,
                        corners: [
                            (left, top),
                            (right, top),
                            (right, top + 0.015),
                            (left, top + 0.015),
                        ],
                    });
                }
                left = right + 0.006;
            }
            words
        })
        .collect()
}

/// What was asked to be deleted: every paper of a member, or the one named.
type Deleted = (Area, MemberId, Option<String>);

/// The papers' bucket in memory: a link names the object it opens.
#[derive(Default)]
pub struct MemoryPapers {
    objects: Mutex<BTreeMap<(Area, MemberId, String), Vec<u8>>>,
    deleted: Mutex<Vec<Deleted>>,
}

fn locked<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl MemoryPapers {
    /// What is in `area` now, as (member, name), in order.
    pub fn names(&self, area: Area) -> Vec<(MemberId, String)> {
        locked(&self.objects)
            .keys()
            .filter(|key| key.0 == area)
            .map(|key| (key.1, key.2.clone()))
            .collect()
    }

    /// What was asked to be deleted from where painted papers are, since this was last asked.
    pub fn deleted(&self) -> Vec<(MemberId, Option<String>)> {
        std::mem::take(&mut *locked(&self.deleted))
            .into_iter()
            .filter(|deleted| deleted.0 == Area::Kept)
            .map(|(_, member_id, name)| (member_id, name))
            .collect()
    }
}

#[async_trait]
impl PaperStore for MemoryPapers {
    async fn put(
        &self,
        area: Area,
        member: MemberId,
        name: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<()> {
        locked(&self.objects).insert((area, member, name.to_owned()), body);
        Ok(())
    }
    async fn get(
        &self,
        area: Area,
        member: MemberId,
        name: &str,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(locked(&self.objects)
            .get(&(area, member, name.to_owned()))
            .cloned())
    }
    async fn delete(&self, area: Area, member: MemberId, name: Option<&str>) -> anyhow::Result<()> {
        let prefix = name.unwrap_or_default();
        locked(&self.objects)
            .retain(|key, _| !(key.0 == area && key.1 == member && key.2.starts_with(prefix)));
        locked(&self.deleted).push((area, member, name.map(str::to_owned)));
        Ok(())
    }
    async fn view_url(
        &self,
        _: Area,
        member: MemberId,
        name: &str,
        _: Duration,
    ) -> anyhow::Result<String> {
        Ok(format!("https://example.invalid/{member}/{name}"))
    }
}

/// The erasure ledger in memory.
#[derive(Default)]
pub struct MemoryLedger {
    records: Mutex<BTreeMap<MemberId, Vec<Record>>>,
    dark: Mutex<BTreeSet<MemberId>>,
}

impl MemoryLedger {
    /// What `member`'s records say, the oldest first.
    pub fn steps(&self, member: MemberId) -> Vec<Step> {
        locked(&self.records)
            .get(&member)
            .map(|of| of.iter().map(|record| record.step).collect())
            .unwrap_or_default()
    }

    /// Makes every record of `member` `days` older.
    pub fn age(&self, member: MemberId, days: i64) {
        locked(&self.records)
            .entry(member)
            .or_default()
            .iter_mut()
            .for_each(|record| record.at -= TimeDelta::days(days));
    }

    /// Whether `member`'s records do not answer from now on.
    pub fn darken(&self, member: MemberId, dark: bool) {
        if dark {
            locked(&self.dark).insert(member);
        } else {
            locked(&self.dark).remove(&member);
        }
    }
}

#[async_trait]
impl ErasureLedger for MemoryLedger {
    async fn newest(&self, member: MemberId) -> anyhow::Result<Option<Record>> {
        let dark = locked(&self.dark).contains(&member);
        anyhow::ensure!(!dark, "no answer");
        let newest = locked(&self.records)
            .get(&member)
            .and_then(|of| of.last().copied());
        // As long as S3 takes: another who did not wait for the member's lock would read the same record meanwhile.
        tokio::time::sleep(Duration::from_millis(20)).await;
        Ok(newest)
    }

    async fn append(&self, member: MemberId, number: u32, step: Step) -> anyhow::Result<()> {
        let mut records = locked(&self.records);
        let of = records.entry(member).or_default();
        let next = of.last().map_or(1, |newest| newest.number + 1);
        if number == next {
            let at = Utc::now();
            of.push(Record { number, step, at });
        }
        drop(records);
        anyhow::ensure!(number == next, "record {number}, where {next} is next");
        Ok(())
    }
}

/// The members' keys: none is kept, and which were asked to be deleted.
#[derive(Default)]
pub struct Shredded(Mutex<Vec<MemberId>>);

impl Shredded {
    /// Whose key was asked to be deleted since this was last asked.
    pub fn taken(&self) -> Vec<MemberId> {
        std::mem::take(&mut *locked(&self.0))
    }
}

#[async_trait]
impl MemberKeys for Shredded {
    async fn get(&self, _: MemberId) -> anyhow::Result<Option<Vec<u8>>> {
        Ok(None)
    }
    async fn create(&self, _: MemberId, _: &[u8]) -> anyhow::Result<bool> {
        Ok(true)
    }
    async fn shred(&self, member_id: MemberId) -> anyhow::Result<()> {
        locked(&self.0).push(member_id);
        Ok(())
    }
}

/// How many pixels a letter's dots are apart, and a row of 3 by 5 of them is high.
const DOT: f32 = 4.0;
const HIGH: f32 = 5.0 * DOT;

/// The dots of `letter`, 3 across and 5 down: a digit's and a dash's own, any other's a frame of its corners.
fn dots(letter: char) -> [bool; 15] {
    let drawn = match letter {
        '0' => "111101101101111",
        '1' => "010110010010111",
        '2' => "111001111100111",
        '3' => "111001111001111",
        '4' => "101101111001001",
        '5' => "111100111001111",
        '6' => "111100111101111",
        '7' => "111001001001001",
        '8' => "111101111101111",
        '9' => "111101111001111",
        '-' => "000000111000000",
        '*' => "000010111010000",
        _ => "101000010000101",
    };
    let mut dots = [false; 15];
    for (dot, on) in dots.iter_mut().zip(drawn.chars()) {
        *dot = on == '1';
    }
    dots
}

/// How far a letter is from the next: not quite what the covering takes it for, as in print.
const fn advance(letter: char) -> f32 {
    match letter {
        '0'..='9' => 16.0,
        c if c.is_ascii() => 13.0,
        _ => 27.0,
    }
}

/// A letter where it stands before the page is turned: its left and top.
struct Letter {
    says: char,
    at: (f32, f32),
}

/// A page of text, drawn and read by its pixels.
#[derive(Clone)]
pub struct Sheet {
    /// How many pixels wide it is, which tells it from the reader's other pages.
    pub width: u32,
    /// How far it is turned, in degrees.
    pub turned: f32,
    /// The reader names a word's corners as the page lies, not as its letters stand.
    pub corners_as_it_lies: bool,
    /// Its lines and where each starts, before it is turned.
    pub lines: Vec<(f32, f32, String)>,
}

impl Sheet {
    /// A page `width` wide whose `lines` stand one under another.
    pub fn new(width: u32, lines: &[&str]) -> Self {
        Self {
            width,
            turned: 0.0,
            corners_as_it_lies: false,
            lines: (0_u8..)
                .zip(lines)
                .map(|(at, line)| {
                    (
                        250.0,
                        f32::from(at).mul_add(36.0, 500.0),
                        (*line).to_owned(),
                    )
                })
                .collect(),
        }
    }

    /// The page turned by `degrees`.
    pub const fn turned(mut self, degrees: f32) -> Self {
        self.turned = degrees;
        self
    }

    const fn height(&self) -> u32 {
        self.width + 300
    }

    #[allow(clippy::cast_precision_loss, reason = "a page is a few hundred pixels")]
    const fn size(&self) -> (f32, f32) {
        (self.width as f32, self.height() as f32)
    }

    /// Where the point `at` of the page is once it is turned about its middle.
    fn turn(&self, at: (f32, f32)) -> (f32, f32) {
        let (wide, high) = self.size();
        let (x, y) = (at.0 - wide / 2.0, at.1 - high / 2.0);
        let (sin, cos) = self.turned.to_radians().sin_cos();
        (
            y.mul_add(-sin, x.mul_add(cos, wide / 2.0)),
            y.mul_add(cos, x.mul_add(sin, high / 2.0)),
        )
    }

    /// The letters of each word of `line`.
    fn words(line: &(f32, f32, String)) -> Vec<Vec<Letter>> {
        let mut left = line.0;
        line.2
            .split(' ')
            .map(|word| {
                let letters = word
                    .chars()
                    .map(|says| {
                        let at = (left, line.1);
                        left += advance(says);
                        Letter { says, at }
                    })
                    .collect();
                left += advance(' ');
                letters
            })
            .collect()
    }

    /// The page as a photo.
    pub fn photo(&self) -> anyhow::Result<Vec<u8>> {
        let mut page = RgbImage::from_pixel(self.width, self.height(), Rgb([250, 250, 250]));
        for letter in self.lines.iter().flat_map(Self::words).flatten() {
            for (at, _) in spots(letter.at)
                .into_iter()
                .zip(dots(letter.says))
                .filter(|(_, on)| *on)
            {
                for step in 0_u8..64 {
                    let (across, down) = (f32::from(step % 8) / 2.0, f32::from(step / 8) / 2.0);
                    let (x, y) = pixel(self.turn((at.0 + across, at.1 + down)));
                    if let Some(pixel) = page.get_pixel_mut_checked(x, y) {
                        *pixel = Rgb([20, 20, 20]);
                    }
                }
            }
        }
        open::jpeg(&page)
    }

    /// What `letter` reads as on `page`: nothing when it is all black, a digit or a dash as its dots are nearest to.
    fn seen(&self, page: &RgbImage, letter: &Letter) -> Option<char> {
        let dark = spots(letter.at).map(|(x, y)| {
            let (x, y) = pixel(self.turn((x + DOT / 2.0, y + DOT / 2.0)));
            page.get_pixel_checked(x, y)
                .is_none_or(|pixel| pixel.0[0] < 128)
        });
        if dark == [true; 15] {
            return None;
        }
        if !letter.says.is_ascii_digit() {
            return Some(letter.says);
        }
        "0123456789".chars().min_by_key(|digit| {
            dots(*digit)
                .iter()
                .zip(dark)
                .filter(|(on, dark)| **on != *dark)
                .count()
        })
    }

    /// What `page`, this sheet painted or not, still says.
    fn read(&self, page: &RgbImage) -> Vec<Word> {
        self.lines
            .iter()
            .flat_map(|line| {
                Self::words(line)
                    .iter()
                    .flat_map(|letters| {
                        let seen: Vec<_> = letters
                            .iter()
                            .map(|letter| (letter, self.seen(page, letter)))
                            .collect();
                        // Painted letters part a word in two.
                        seen.split(|(_, seen)| seen.is_none())
                            .filter_map(|part| self.word(part))
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    fn word(&self, letters: &[(&Letter, Option<char>)]) -> Option<Word> {
        let (first, last) = (letters.first()?.0, letters.last()?.0);
        let (left, top) = first.at;
        let (right, bottom) = (last.at.0 + advance(last.says), top + HIGH);
        let (wide, high) = self.size();
        let mut corners = [(left, top), (right, top), (right, bottom), (left, bottom)].map(|at| {
            let (x, y) = self.turn(at);
            (x / wide, y / high)
        });
        if self.corners_as_it_lies {
            corners.rotate_left(2);
        }
        Some(Word {
            text: letters.iter().filter_map(|letter| letter.1).collect(),
            confidence: 99.0,
            corners,
        })
    }
}

/// Where the dots of the letter at `at` start, a little in from its left.
fn spots(at: (f32, f32)) -> [(f32, f32); 15] {
    let mut spots = [(0.0, 0.0); 15];
    for (nth, spot) in (0_u8..).zip(spots.iter_mut()) {
        *spot = (
            f32::from(nth % 3).mul_add(DOT, at.0 + 1.0),
            f32::from(nth / 3).mul_add(DOT, at.1),
        );
    }
    spots
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a point of the page is a small positive number"
)]
const fn pixel((x, y): (f32, f32)) -> (u32, u32) {
    (x.max(0.0) as u32, y.max(0.0) as u32)
}

/// A reader of these sheets by the pixels it is sent; it refuses any other page.
pub struct Reads(pub Vec<Sheet>);

#[async_trait]
impl TextReader for Reads {
    async fn words(&self, document: &[u8]) -> anyhow::Result<Option<Vec<Word>>> {
        let widths: BTreeSet<u32> = self.0.iter().map(|sheet| sheet.width).collect();
        anyhow::ensure!(widths.len() == self.0.len(), "two sheets of one width");
        let page = open::pixels(document)?;
        Ok(self
            .0
            .iter()
            .find(|sheet| sheet.width == page.width())
            .map(|sheet| sheet.read(&page)))
    }
}

/// A mailbox of the synthetic mails `a` and `b`, `b` the newer by a minute.
pub struct TwoMails;

#[async_trait]
impl Mailbox for TwoMails {
    async fn list(&self) -> anyhow::Result<Vec<(DateTime<Utc>, String)>> {
        Ok(vec![
            (DateTime::UNIX_EPOCH, "a".to_owned()),
            (DateTime::UNIX_EPOCH + TimeDelta::minutes(1), "b".to_owned()),
        ])
    }

    async fn read(&self, id: &str, _bytes: u64) -> anyhow::Result<Option<Mail>> {
        Ok(["a", "b"].contains(&id).then(|| Mail {
            bytes: b"X-SES-Virus-Verdict: PASS\r\nFrom: x@example.test\r\nSubject: s\r\n\r\nhi\r\n"
                .to_vec(),
            size: 9,
            at: DateTime::UNIX_EPOCH,
        }))
    }
}
