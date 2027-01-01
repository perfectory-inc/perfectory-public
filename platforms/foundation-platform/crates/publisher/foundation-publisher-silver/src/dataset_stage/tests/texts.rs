//! The one number a document hides, and the words it keeps of a text written in HTML: the functions the sale sections' SQL
//! calls, each on what a site writes.

use anyhow::{bail, Context};
use foundation_shared_kernel::{decode_provider_html_text, entity_references};
use serde_json::{json, Value};

use crate::duckdb_parquet_stage::open_engine;

/// Each after those it calls.
const FUNCTIONS: [&str; 4] = [
    include_str!("../../../../../../datasets/functions/resident_number.sql"),
    include_str!("../../../../../../datasets/functions/whole_numbers_hidden.sql"),
    include_str!("../../../../../../datasets/functions/html_plain.sql"),
    include_str!("../../../../../../datasets/functions/person_name.sql"),
];
const PERSONAL_DATA: &str = include_str!("../../../../../../config/personal-data.contract.json");
/// Lines every language that looks for a number is held to.
const CASES: &str = include_str!("../../../../../../config/personal-data-cases.json");

/// What the expression `called` makes of the text `said`.
fn made(called: &str, said: &str) -> anyhow::Result<Option<String>> {
    let connection = open_engine(None, None)?;
    let data = format!("CAST('{}' AS JSON)", PERSONAL_DATA.replace('\'', "''"));
    connection.execute_batch(&FUNCTIONS.concat().replace("@personal_data@", &data))?;
    let sql = format!("SELECT {called} FROM (SELECT CAST(? AS VARCHAR) AS said)");
    Ok(connection.query_row(&sql, [said], |row| row.get(0))?)
}

/// An auction's words show what the institution published, but for a resident number that shows all its digits.
#[test]
fn a_resident_number_that_shows_whole_is_hidden_and_nothing_else_is() -> anyhow::Result<()> {
    let cases: Value = serde_json::from_str(CASES)?;
    let cases: Vec<Vec<String>> = serde_json::from_value(cases["whole"].clone())?;
    for case in &cases {
        let (said, shown) = match case.as_slice() {
            [said, shown] => (said, shown),
            [said] => (said, said),
            _ => bail!("{case:?}"),
        };
        // A document is looked into as the one JSON text it is, where a line ends in two letters.
        let document =
            |words: &str| json!({ "said": format!("앞\n{words}"), "won": 9_909_091_999_999_i64 });
        let hidden = made("whole_numbers_hidden(said)", &document(said).to_string())?;
        let hidden: Value = serde_json::from_str(&hidden.context("a text")?)?;
        assert_eq!(hidden, document(shown));
    }
    Ok(())
}

/// A name is shown with what its source wrote beside it, and an empty one is none.
#[test]
fn a_name_is_shown_as_it_was_published() -> anyhow::Result<()> {
    for (said, shown) in [
        ("주식회사 합성21", Some("주식회사 합성21")),
        (" 홍길동(1999.09.09) ", Some("홍길동(1999.09.09)")),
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
