//! Whether an edition may come into service: its numbers, its ids and its documents are of the same parcels, which are
//! those of the registry, and no number that leads to a parcel today is lost.
//!
//! Each list says which release it was built of, and a [switch](crate::write::Writer::switch) asks that first. Here the
//! files are read, by the way a customer's question takes: what was written wrong is seen before anybody is told it. They
//! are read a file or a 동 at a time, for a nation's parcels are more than the memory holds.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};

use anyhow::ensure;
use arrow_array::RecordBatch;
use futures_util::future::try_join;
use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};
use serde::{Deserialize, Serialize};

use crate::datasets::{PARCEL, PARCEL_ID, PARCEL_NUMBER};
use crate::read::{Files, Keys, Served, Store, FILES_AT_ONCE};
use crate::shape::{texts, Document, Edition, FileLine, List, DOCUMENT, KEY, KEYS_A_FILE, PLACE};

#[cfg(test)]
mod tests;

/// The datasets that are held against each other.
pub(crate) const DATASETS: [&str; 3] = [PARCEL, PARCEL_ID, PARCEL_NUMBER];

/// What a number says of a parcel that has not ended.
const STANDING: &str = "standing";

/// How many characters of a number, and of a parcel's key, name a 시도, and how many a 동.
const SIDO: usize = 2;
const TOWN: usize = 10;

/// What an edition was found to hold.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Checked {
    /// How many parcels have a document.
    pub parcels: u64,
    /// What became of the numbers, by their first two digits.
    pub numbers: BTreeMap<String, BTreeMap<Became, u64>>,
}

/// What became of a number since the edition before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Became {
    /// It was not there.
    Added,
    /// It led to a parcel that stood, and leads to one that has ended.
    Ended,
    /// It leads to another parcel, or says something else of it.
    Changed,
    /// It says what it said.
    Same,
}

/// Holds the edition that is to come to itself, to the one in service `now` and to how many parcels stand in the
/// registry, by the first two digits of their numbers. In a `rehearsal` a 시도 of which nothing is there is not missed.
///
/// # Errors
///
/// They are not of the same parcels, or a file cannot be read.
pub(crate) async fn check<S: Store>(
    files: &Files<S>,
    coming: &Edition,
    now: &Edition,
    standing: &BTreeMap<String, u64>,
    rehearsal: bool,
) -> anyhow::Result<Checked> {
    let coming = files.open_edition(coming.clone(), &[]).await?;
    let now = files.open_edition(now.clone(), &[&coming]).await?;

    let documents = parcels(files, &coming, PARCEL, &[KEY], documented);
    let ids = parcels(
        files,
        &coming,
        PARCEL_ID,
        &["born_in", "place_id", KEY],
        identified,
    );
    let (documents, ids) = try_join(documents, ids).await?;

    let mut checked = Checked {
        parcels: documents.values().map(|(count, _)| count).sum(),
        ..Checked::default()
    };
    let (mut stand, mut wrong) = (BTreeMap::new(), Wrong::new());
    let both = [&coming, &now].into_iter();
    let both = both.flat_map(|of| lines(of, PARCEL_NUMBER));
    let towns = both.map(|line| start(&line.first_key, TOWN).to_owned());
    let towns: BTreeSet<String> = towns.collect();
    let followed = towns
        .into_iter()
        .map(|town| follow(files, &coming, &now, town));
    let mut followed = stream::iter(followed).buffer_unordered(FILES_AT_ONCE);
    while let Some(town) = followed.try_next().await? {
        let numbers = checked.numbers.entry(town.sido.clone()).or_default();
        for (became, count) in town.numbers {
            *numbers.entry(became).or_default() += count;
        }
        *stand.entry(town.sido).or_default() += town.standing;
        for (what, (count, such)) in town.wrong {
            wrong.entry(what).or_insert((0, such)).0 += count;
        }
    }

    let numbers = wrong
        .iter()
        .map(|(what, (count, such))| format!("{count} numbers {what}, such as {such}"));
    let parcels = apart(&documents, &ids)
        .into_iter()
        .map(|(sido, one, other)| {
            let (one, other) = (one.0, other.0);
            format!("the {one} parcels of {sido} with a document are not the {other} with an id")
        });
    let standing = apart(standing, &stand)
        .into_iter()
        .filter(|(sido, ..)| !rehearsal || documents.contains_key(sido) || stand.contains_key(sido))
        .map(|(sido, there, told)| {
            format!("{there} parcels stand in {sido}, and {told} of its numbers are of one")
        });
    let wrong: Vec<String> = numbers.chain(parcels).chain(standing).collect();
    ensure!(
        wrong.is_empty(),
        "edition {} is not of one set of parcels: {}",
        coming.edition.edition,
        wrong.join("; ")
    );
    Ok(checked)
}

/// What is wrong with how many numbers, and the parcel of one of them.
type Wrong = BTreeMap<&'static str, (u64, String)>;

/// How many parcels, and the sum of their fingerprints: two sets of as many with one sum are the same.
type Sum = (u64, u64);

/// The parcels a dataset has, by the first two digits of the towns they were born in. `named` gives those of some rows.
async fn parcels<S: Store>(
    files: &Files<S>,
    of: &Served,
    dataset: &str,
    columns: &[&str],
    named: fn(&RecordBatch) -> anyhow::Result<Vec<String>>,
) -> anyhow::Result<BTreeMap<String, Sum>> {
    let lines = lines(of, dataset);
    let read =
        (0..lines.len()).map(|at| files.rows_of(dataset, &lines[at], vec![Keys::All], columns));
    let mut read = stream::iter(read).buffer_unordered(FILES_AT_ONCE);
    let mut parcels: BTreeMap<String, Sum> = BTreeMap::new();
    while let Some(rows) = read.try_next().await? {
        for rows in &rows {
            for parcel in named(rows)? {
                let sido = start(&parcel, SIDO).to_owned();
                let (count, sum) = parcels.entry(sido).or_default();
                let fingerprint = BuildHasherDefault::<DefaultHasher>::default().hash_one(parcel);
                (*count, *sum) = (*count + 1, sum.wrapping_add(fingerprint));
            }
        }
    }
    Ok(parcels)
}

/// The parcels that some rows of documents are of.
fn documented(rows: &RecordBatch) -> anyhow::Result<Vec<String>> {
    let keys = texts(rows, KEY)?.iter().flatten();
    Ok(keys.map(str::to_owned).collect())
}

/// The parcels that some rows of ids are of. One that was merged names another's.
fn identified(rows: &RecordBatch) -> anyhow::Result<Vec<String>> {
    let (ids, born_in) = (texts(rows, KEY)?, texts(rows, "born_in")?);
    let place_id = texts(rows, "place_id")?;
    let own = (0..rows.num_rows()).filter(|at| place_id.value(*at).is_empty());
    let own = own.map(|at| [born_in.value(at), ids.value(at)].concat());
    Ok(own.collect())
}

/// What was found of the numbers of one 동.
struct Town {
    sido: String,
    numbers: BTreeMap<Became, u64>,
    /// How many of them are the number of a parcel that stands.
    standing: u64,
    wrong: Wrong,
}

/// What a number says of its parcel, and what the parcel's document says of itself.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
struct Says<'a> {
    pnu: &'a str,
    status: &'a str,
    now_at: Option<&'a str>,
}

/// Where a number leads.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Way<'a> {
    born_in: &'a str,
    place_id: &'a str,
    says: Says<'a>,
}

impl Way<'_> {
    /// The key of its parcel.
    fn parcel(&self) -> String {
        [self.born_in, self.place_id].concat()
    }

    fn became(&self, before: Option<&Self>) -> Became {
        let Some(before) = before else {
            return Became::Added;
        };
        if self == before {
            Became::Same
        } else if before.says.status == STANDING && self.says.status != STANDING {
            Became::Ended
        } else {
            Became::Changed
        }
    }
}

/// Follows every number of a 동 to its parcel, in the edition that is to come and in the one in service.
async fn follow<S: Store>(
    files: &Files<S>,
    coming: &Served,
    now: &Served,
    town: String,
) -> anyhow::Result<Town> {
    const COLUMNS: [&str; 6] = ["born_in", "place_id", "pnu", "status", "now_at", KEY];
    let under = |town: &str| Keys::Under(town.to_owned());
    let after = rows(files, coming, PARCEL_NUMBER, vec![under(&town)], &COLUMNS).await?;
    let before = rows(files, now, PARCEL_NUMBER, vec![under(&town)], &COLUMNS).await?;
    let (after, before) = (ways(&after)?, ways(&before)?);

    let born: BTreeSet<&str> = after.values().map(|way| way.born_in).collect();
    let born = born.into_iter().map(under).collect();
    let there = rows(files, coming, PARCEL, born, &[KEY]).await?;
    let there = there.iter().map(|rows| texts(rows, KEY));
    let there = there.collect::<anyhow::Result<Vec<_>>>()?;
    let there: HashSet<&str> = there.into_iter().flatten().flatten().collect();

    let mut found = Town {
        sido: start(&town, SIDO).to_owned(),
        numbers: BTreeMap::new(),
        standing: 0,
        wrong: Wrong::new(),
    };
    let mut wrong = |what: &'static str, parcel: String| {
        found.wrong.entry(what).or_insert((0, parcel)).0 += 1;
    };
    for (_, way) in before
        .iter()
        .filter(|(number, _)| !after.contains_key(*number))
    {
        wrong(
            "that lead to a parcel in service lead nowhere",
            way.parcel(),
        );
    }
    let mut told = Vec::new();
    for (number, way) in &after {
        let became = way.became(before.get(number));
        *found.numbers.entry(became).or_default() += 1;
        found.standing += u64::from(way.says.status == STANDING && way.says.pnu == *number);
        let parcel = way.parcel();
        if !there.contains(parcel.as_str()) {
            wrong("lead to a parcel without a document", parcel);
        } else if became != Became::Same {
            told.push((parcel, way.says));
        }
    }
    for told in told.chunks(KEYS_A_FILE) {
        let keys = told.iter().map(|(parcel, _)| Keys::One(parcel.clone()));
        let documents = rows(files, coming, PARCEL, keys.collect(), &[DOCUMENT, KEY]).await?;
        let documents = places(&documents)?;
        for (parcel, says) in told {
            if documents.get(parcel.as_str()) != Some(says) {
                let what = "say something else than the document of their parcel";
                wrong(what, parcel.clone());
            }
        }
    }
    Ok(found)
}

/// The numbers of some rows, and where each leads.
fn ways(rows: &[RecordBatch]) -> anyhow::Result<BTreeMap<&str, Way<'_>>> {
    /// What a file leaves out: that a number is the parcel's own, and that none stands in a parcel's place.
    fn said(text: &str) -> Option<&str> {
        Some(text).filter(|text| !text.is_empty())
    }
    let mut ways = BTreeMap::new();
    for rows in rows {
        let (numbers, born_in) = (texts(rows, KEY)?, texts(rows, "born_in")?);
        let (place_id, pnu) = (texts(rows, "place_id")?, texts(rows, "pnu")?);
        let (status, now_at) = (texts(rows, "status")?, texts(rows, "now_at")?);
        for (at, number) in numbers.iter().flatten().enumerate() {
            let says = Says {
                pnu: said(pnu.value(at)).unwrap_or(number),
                status: status.value(at),
                now_at: said(now_at.value(at)),
            };
            let way = Way {
                born_in: born_in.value(at),
                place_id: place_id.value(at),
                says,
            };
            ways.insert(number, way);
        }
    }
    Ok(ways)
}

/// What the documents of some rows say of their parcels, by these' keys.
fn places(rows: &[RecordBatch]) -> anyhow::Result<HashMap<&str, Says<'_>>> {
    let mut places = HashMap::new();
    for rows in rows {
        let documents = texts(rows, KEY)?.iter().zip(texts(rows, DOCUMENT)?);
        for (parcel, document) in documents.filter_map(|(parcel, document)| parcel.zip(document)) {
            let document: Document<'_> = serde_json::from_str(document)?;
            if let Some(place) = document.sections.get(PLACE) {
                places.insert(parcel, serde_json::from_str(place.get())?);
            }
        }
    }
    Ok(places)
}

/// The rows of a dataset, which an edition may be without.
async fn rows<S: Store>(
    files: &Files<S>,
    of: &Served,
    dataset: &str,
    wanted: Vec<Keys>,
    columns: &[&str],
) -> anyhow::Result<Vec<RecordBatch>> {
    if lines(of, dataset).is_empty() {
        return Ok(Vec::new());
    }
    files.rows(of, dataset, wanted, columns).await
}

/// The files of a dataset, which an edition may be without.
fn lines<'a>(of: &'a Served, dataset: &str) -> &'a [FileLine] {
    of.list(dataset).map_or(&[][..], List::files)
}

/// The first `characters` of a key.
fn start(key: &str, characters: usize) -> &str {
    key.get(..characters).unwrap_or(key)
}

/// Where two counts by 시도 are not the same.
fn apart<T: Copy + Default + PartialEq>(
    one: &BTreeMap<String, T>,
    other: &BTreeMap<String, T>,
) -> Vec<(String, T, T)> {
    let of = |counts: &BTreeMap<String, T>, sido| counts.get(sido).copied().unwrap_or_default();
    let sidos: BTreeSet<&String> = one.keys().chain(other.keys()).collect();
    let both = sidos
        .into_iter()
        .map(|sido| (sido.clone(), of(one, sido), of(other, sido)));
    both.filter(|(_, one, other)| one != other).collect()
}
