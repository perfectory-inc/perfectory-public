use foundation_publisher_core::provider_outcome::is_stop;
use reqwest::header::HeaderMap;

use super::*;
use crate::sources;

// Synthetic only: made-up file names and zip-looking bytes with no real rows (public repository).

/// One record as the guide lays it out (§3.2). A blank `name` carries no file, whatever `size` says.
pub(crate) fn record(day: &str, name: &str, size: usize, result: &str, code: &str) -> Vec<u8> {
    let mut record = format!("01{day}{name:<50}{size:010}{result}{code}N{day}").into_bytes();
    record.resize(HEADER_BYTES, b' ');
    record
}

/// The file of one day, and its record.
pub(crate) fn file(day: &str, code: &str, bytes: &[u8]) -> Vec<u8> {
    let name = format!("AlterD.JUSURB.{day}.ZIP");
    let mut record = record(day, &name, bytes.len(), "P0000", code);
    record.extend_from_slice(bytes);
    record
}

fn answer(headers: &[(&'static str, &str)], body: Vec<u8>) -> anyhow::Result<Answer<Bytes>> {
    let mut map = HeaderMap::new();
    for (name, value) in headers {
        map.insert(*name, value.parse()?);
    }
    Ok(Answer {
        status: 200,
        headers: map,
        body: body.into(),
    })
}

fn refusal(headers: &[(&'static str, &str)], body: Vec<u8>) -> anyhow::Result<anyhow::Error> {
    let given = files("300001", &answer(headers, body)?);
    given.err().context("the answer is refused")
}

#[test]
fn the_catalog_s_twelve_are_asked_by_five_codes() -> anyhow::Result<()> {
    let (spec, _) = sources::named("juso-electronic-map-bulk")?;
    assert_eq!(spec.windows()?.days, 10);
    let mut codes = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (slug, dataset) in &spec.datasets {
        let asked = dataset.windows()?;
        assert_eq!(asked.operation, format!("juso_{slug}"));
        let how = (&asked.code, &asked.change, asked.settles_in_days);
        codes.entry(how).or_default().push(slug);
    }
    let count: Vec<_> = codes
        .iter()
        .map(|((code, change, settles), kinds)| {
            (code.as_str(), change.as_str(), *settles, kinds.len())
        })
        .collect();
    let daily = |code, kinds| (code, "D", 0, kinds);
    assert_eq!(
        count,
        [
            daily("100001", 1),
            daily("300001", 2),
            daily("300002", 1),
            daily("300003", 3),
            ("300006", "M", 62, 5)
        ]
    );
    Ok(())
}

#[test]
fn a_file_is_read_at_the_guide_s_offsets_and_a_day_without_one_takes_no_bytes() -> anyhow::Result<()>
{
    let mut body = record("20990101", "", 7, "E1001", "300001");
    body.extend(file("20990102", "300001", b"PK\x03\x04two"));
    let given = files("300001", &answer(&[("total_count", "2")], body)?)?;
    let [file] = given.as_slice() else {
        bail!("{} files", given.len())
    };
    assert_eq!(file.id, "alterd-jusurb-20990102-daily-20990102");
    assert_eq!(file.name, "AlterD.JUSURB.20990102.ZIP");
    assert_eq!(file.day, NaiveDate::from_ymd_opt(2099, 1, 2));
    assert_eq!(&file.bytes[..], b"PK\x03\x04two");
    assert_eq!(
        file.said,
        json!({"juso_header": {
            "file_sequence": "01",
            "base_date": "20990102",
            "file_name": "AlterD.JUSURB.20990102.ZIP",
            "result_code": "P0000",
            "request_code": "300001",
            "retry": false,
            "created_date": "20990102",
        }})
    );
    let changes = Changes {
        path: String::new(),
        key: String::new(),
    };
    assert_eq!(changes.day_of(&file.id), file.day);
    assert_eq!(
        changes.day_of("alterd-jusurb-20990102-retry-20990205"),
        file.day
    );
    assert_eq!(changes.day_of("asked-until-D"), None);
    Ok(())
}

#[test]
fn a_file_made_again_the_same_day_is_another() -> anyhow::Result<()> {
    let mut body = file("20990102", "300001", b"PK\x03\x04two");
    body[81] = b'Y';
    let given = files("300001", &answer(&[], body)?)?;
    assert_eq!(given[0].id, "alterd-jusurb-20990102-retry-20990102");
    Ok(())
}

#[test]
fn a_refusal_of_the_key_or_the_code_stops_the_source_wherever_it_is_said() -> anyhow::Result<()> {
    assert!(is_stop(&refusal(&[("err_code", "E0001")], Vec::new())?));
    let mut body = file("20990101", "300001", b"PK\x03\x04one");
    body.extend(record("20990102", "", 0, "E1008", "300001"));
    assert!(is_stop(&refusal(&[], body)?));
    Ok(())
}

#[test]
fn an_answer_that_is_not_whole_or_not_what_was_asked_gives_nothing() -> anyhow::Result<()> {
    let whole = file("20990101", "300001", b"PK\x03\x04one");
    let cut = whole[..whole.len() - 1].to_vec();
    let fails = [
        (vec![], record("20990101", "", 0, "E1999", "300001")),
        (vec![], record("20990101", "", 0, "Z9999", "300001")),
        (vec![("total_count", "2")], whole),
        (vec![], cut),
        (vec![], b"<html></html>".to_vec()),
        (vec![], Vec::new()),
        (vec![], file("20990101", "300002", b"PK\x03\x04one")),
        (vec![], file("20990101", "300001", b"<html>")),
    ];
    for (headers, body) in fails {
        let shown = String::from_utf8_lossy(&body).into_owned();
        let error = refusal(&headers, body).with_context(|| shown.clone())?;
        assert!(!is_stop(&error), "{shown}");
    }
    Ok(())
}
