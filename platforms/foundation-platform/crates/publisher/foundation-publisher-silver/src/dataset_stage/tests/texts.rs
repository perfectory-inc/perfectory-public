//! What a document hides of a person's, and the words it keeps of a text written in HTML: the functions the sale
//! sections' SQL calls, each on what a site writes.

use anyhow::{bail, Context};
use foundation_shared_kernel::{decode_provider_html_text, entity_references};
use serde_json::{json, Value};

use crate::duckdb_parquet_stage::open_engine;

/// Each after those it calls.
const FUNCTIONS: [&str; 7] = [
    include_str!("../../../../../../datasets/functions/digits_hidden.sql"),
    include_str!("../../../../../../datasets/functions/known_numbers_hidden.sql"),
    include_str!("../../../../../../datasets/functions/personal_numbers_hidden.sql"),
    include_str!("../../../../../../datasets/functions/homes_hidden.sql"),
    include_str!("../../../../../../datasets/functions/html_plain.sql"),
    include_str!("../../../../../../datasets/functions/document_hidden.sql"),
    include_str!("../../../../../../datasets/functions/person_name.sql"),
];
const PERSONAL_DATA: &str = include_str!("../../../../../../config/personal-data.contract.json");
/// Lines every language that hides is held to.
const CASES: &str = include_str!("../../../../../../config/personal-data-cases.json");

/// What the expression `called` makes of the text `said`.
fn made(called: &str, said: &str) -> anyhow::Result<Option<String>> {
    let connection = open_engine(None, None)?;
    let data = format!("CAST('{}' AS JSON)", PERSONAL_DATA.replace('\'', "''"));
    connection.execute_batch(&FUNCTIONS.concat().replace("@personal_data@", &data))?;
    let sql = format!("SELECT {called} FROM (SELECT CAST(? AS VARCHAR) AS said)");
    Ok(connection.query_row(&sql, [said], |row| row.get(0))?)
}

/// A document is hidden as the one JSON text it is. It shows `lines` of what a site wrote, each with what is shown of it:
/// nothing, when all of it is.
fn shows(lines: &[(&str, &str)]) -> anyhow::Result<()> {
    let said = lines.iter().map(|(said, _)| *said).collect::<Vec<_>>();
    let shown = lines
        .iter()
        .map(|(said, shown)| if shown.is_empty() { *said } else { *shown })
        .collect::<Vec<_>>();
    let document = json!({ "said": said.join("\n") }).to_string();
    let hidden = made("document_hidden(said)", &document)?;
    let hidden: Value = serde_json::from_str(&hidden.context("a text")?)?;
    assert_eq!(hidden["said"], shown.join("\n"));
    Ok(())
}

/// A person's numbers in what a site wrote lose their digits, as they do where Python and the member service read a paper.
#[test]
fn the_numbers_of_a_person_are_hidden() -> anyhow::Result<()> {
    let cases: Value = serde_json::from_str(CASES)?;
    let cases: Vec<Vec<String>> = serde_json::from_value(cases["cases"].clone())?;
    let lines = cases.iter().map(|case| match case.as_slice() {
        [said, shown] => Ok((said.as_str(), shown.as_str())),
        [said] => Ok((said.as_str(), "")),
        _ => bail!("{case:?}"),
    });
    shows(&lines.collect::<anyhow::Result<Vec<_>>>()?)
}

/// A value that is no words stays whatever its digits look like, as an amount or a file's address does, and a person's
/// number in one does not.
#[test]
fn a_value_that_is_no_text_is_kept() -> anyhow::Result<()> {
    let document = json!({
        "won": 9_909_091_999_999_i64,
        "case": "20990130000001",
        "address": "https://example.invalid/a?id=99999999999999&b=9999-9999-9999",
        "escaped": "합성 \"공고\"\\n",
        "of_a_person": "990909-1999999",
        "none": null
    });
    let hidden = made("document_hidden(said)", &document.to_string())?;
    let mut shown = document;
    shown["of_a_person"] = json!("○○○○○○-○○○○○○○");
    assert_eq!(
        serde_json::from_str::<Value>(&hidden.context("a text")?)?,
        shown
    );
    Ok(())
}

/// The home written after a person's name is left out, down to its floor and its unit. The name, what goes on after the home and
/// an address that follows no name, as where a lot stands, stay.
#[test]
fn the_home_of_a_person_is_left_out() -> anyhow::Result<()> {
    shows(&[
        (
            "임차인 홍길동 서울특별시 합성구 합성로 99, 101동 202호(합성동, 합성아파트) 보증금 9,000원",
            "임차인 홍길동 (주소 생략) 보증금 9,000원",
        ),
        (
            "채무자 홍길순 합성시 합성읍 합성리 산 99-9 합성주택 제1층 제101호",
            "채무자 홍길순 (주소 생략)",
        ),
        // The line after the name holds it.
        ("점유자 홍길동", ""),
        (
            "주소: 합성군 합성면 합성길 99에 거주",
            "주소: (주소 생략)에 거주",
        ),
        ("물건 소재지 서울특별시 합성구 합성로 99, 101동 202호", ""),
        ("임차인 홍길순이 합성시 합성동을 점유", ""),
        (
            "매수인: 홍길동 합성시 합성동 99",
            "매수인: 홍길동 (주소 생략)",
        ),
    ])
}

/// A name stays, and a birth day or a number written beside it does not.
#[test]
fn a_name_is_shown_without_the_numbers_beside_it() -> anyhow::Result<()> {
    for (said, shown) in [
        ("주식회사 합성21", Some("주식회사 합성21")),
        ("홍길동(1999.09.09)", Some("홍길동(○○○○.○○.○○)")),
        ("홍○○ 990909-9", Some("홍○○ ○○○○○○-○")),
        ("홍길동 99년 9월 9일", Some("홍길동 ○○년 ○월 ○일")),
        ("홍길순(99년생)", Some("홍길순(○○년생)")),
        (" ", None),
    ] {
        assert_eq!(made("person_name(said)", said)?.as_deref(), shown, "{said}");
    }
    Ok(())
}

/// A source writes some texts in HTML and escapes others, once or twice: a document holds the words, a line where the
/// markup ends one.
#[test]
fn a_text_written_in_html_is_shown_by_its_words() -> anyhow::Result<()> {
    let html = "<div class=\"x\"><p>합성<span style=\"y\">공고</span>&nbsp;글<BR/>다음 줄</br>&lt;제시외 건물&gt;</p>\
                <table><tr><td>가</td><td>나</td></tr></table></div>";
    let words = "합성공고 글\n다음 줄\n<제시외 건물>\n가 나";
    let escaped =
        "&amp;lt;제시외 건물&amp;gt; <기타> <A동> 1 < 2 & 3, R&D; &nope; &#10112;&#55296;";
    let read = "<제시외 건물> <기타> <A동> 1 < 2 & 3, R&D; &nope; \u{2780}&#55296;";
    // Every name the platform reads (provider_text.rs), as its decoder reads it, a space for the one that joins words.
    let every_name =
        "&amp;-&apos;-&gt;-&ldquo;-&lsquo;-&lt;-&middot;-&nbsp;-&quot;-&rdquo;-&rsquo;-&sim;-&#39;";
    let decoded = decode_provider_html_text(every_name).replace('\u{a0}', " ");
    assert!(entity_references(&decoded).is_empty());
    for (said, shown) in [
        (html, words),
        (escaped, read),
        (every_name, decoded.as_str()),
        ("줄\n\n  글", "줄\n\n  글"),
    ] {
        assert_eq!(made("html_plain(said)", said)?.as_deref(), Some(shown));
    }
    Ok(())
}
