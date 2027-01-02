//! Where each industrial complex stands, as ILIS states it: its list of complexes, and the detail answer of
//! each complex the list lacks.
//!
//! The profile workbook has no location column. ILIS states the district's code (`addr_cd`) and the address
//! in words (`danji_loc`), and moves the code itself when a district is split or renamed, so it is taken as
//! it stands.

use std::{fs, path::Path};

use anyhow::{bail, Context as _};
use lakehouse_application::{
    resolve_complex_hierarchy, IndustrialComplexAddress, IndustrialComplexAddressBook,
    SourceHierarchyRecord,
};
use serde_json::Value as JsonValue;

use super::{collect_objects_with_extension, locate_single_bronze_object};

const LIST_SLUG: &str = "industrylandorkr__industrial_complex_list";
const DETAIL_SLUG: &str = "industrylandorkr__industrial_complex_detail";

/// Reads the list and the details under `bronze_root`; the list speaks for every complex it holds.
///
/// # Errors
/// There is not exactly one list, or an answer is not of ILIS's shape.
pub(super) fn read_address_book(
    bronze_root: &Path,
) -> anyhow::Result<IndustrialComplexAddressBook> {
    let mut book = IndustrialComplexAddressBook::new();
    let mut tree = Vec::new();
    let list = locate_single_bronze_object(bronze_root, LIST_SLUG, None, "json")?;
    let answer = read_json(&list)?;
    let Some(JsonValue::Array(rows)) = answer.pointer("/result/dataList") else {
        bail!("{} carries no array at /result/dataList", list.display());
    };
    for row in rows {
        if let Some(code) = text(row, "danji_cd") {
            add(&mut book, &mut tree, code, row)?;
        }
    }
    let root = bronze_root
        .join("bronze")
        .join(format!("source={DETAIL_SLUG}"));
    let mut details = Vec::new();
    // None was asked for when the list held every complex.
    if root.is_dir() {
        collect_objects_with_extension(&root, "json", &mut details)?;
    }
    details.sort();
    for path in details {
        let answer = read_json(&path)?;
        let (row, code) = answer
            .pointer("/result/data")
            .and_then(|row| Some((row, text(row, "danji_cd")?)))
            .with_context(|| format!("{} names no complex at /result/data", path.display()))?;
        if book.get(&code).is_none() {
            add(&mut book, &mut tree, code, row)?;
        }
    }
    for (code, place) in resolve_complex_hierarchy(&tree) {
        book.insert_hierarchy(&code, place);
    }
    Ok(book)
}

/// What one answer says of `code`. One without an address in words stays out of the book.
fn add(
    book: &mut IndustrialComplexAddressBook,
    tree: &mut Vec<SourceHierarchyRecord>,
    code: String,
    row: &JsonValue,
) -> anyhow::Result<()> {
    if let Some(words) = text(row, "danji_loc") {
        // A code of another shape names no district: the complex keeps its words alone.
        let address = IndustrialComplexAddress::try_new(text(row, "addr_cd").as_deref(), &words)
            .or_else(|_| IndustrialComplexAddress::try_new(None, &words))?;
        book.insert(&code, address)?;
    }
    tree.push(SourceHierarchyRecord {
        official_complex_code: code,
        level: text(row, "sub_dan"),
        parent_code: text(row, "danji_up_cd"),
    });
    Ok(())
}

fn read_json(path: &Path) -> anyhow::Result<JsonValue> {
    let bytes = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("{} is not JSON", path.display()))
}

/// One field as trimmed text, ILIS writing some codes as numbers; `null`, absence and blank are all none.
fn text(row: &JsonValue, field: &str) -> Option<String> {
    let text = match row.get(field)? {
        JsonValue::String(text) => text.trim().to_owned(),
        JsonValue::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::path::PathBuf;

    use lakehouse_application::ParentMethod;
    use serde_json::json;
    use uuid::Uuid;

    /// A Bronze root holding `answers`, each under its source's slug and its own name.
    fn bronze(answers: &[(&str, &str, JsonValue)]) -> anyhow::Result<PathBuf> {
        let root = std::env::temp_dir().join(format!("complex-addresses-{}", Uuid::new_v4()));
        for (slug, name, answer) in answers {
            let path = root
                .join("bronze")
                .join(format!("source={slug}"))
                .join(name);
            fs::create_dir_all(path.parent().context("a file lies in a folder")?)?;
            fs::write(path, answer.to_string())?;
        }
        Ok(root)
    }

    fn list(rows: &JsonValue) -> JsonValue {
        json!({"result": {"dataList": rows}})
    }

    #[test]
    fn the_list_says_where_each_complex_stands() -> anyhow::Result<()> {
        let root = bronze(&[(
            LIST_SLUG,
            "page-1.json",
            list(&json!([
                {"danji_cd": "999990", "addr_cd": "9912300000", "danji_loc": " 어느도 어느시 ", "sub_dan": "0", "danji_up_cd": null},
                {"danji_cd": 999_991, "addr_cd": 9_912_325_000_i64, "danji_loc": "어느도 어느읍", "sub_dan": 1},
                {"danji_cd": "999980", "addr_cd": "99123", "danji_loc": "어느도 일원"},
                {"danji_cd": "999970", "addr_cd": " ", "danji_loc": "어느도 일대"},
                {"danji_cd": "999960", "addr_cd": "9912300000", "danji_loc": " "},
                {"danji_cd": null, "addr_cd": "9912300000", "danji_loc": "어느도"},
            ])),
        )])?;

        let book = read_address_book(&root)?;

        let said = |code: &str| {
            book.get(code).map(|address| {
                (
                    address.sigungu_code(),
                    address.primary_bjdong_code(),
                    address.address_text(),
                )
            })
        };
        assert_eq!(said("999990"), Some((Some("99123"), None, "어느도 어느시")));
        assert_eq!(
            said("999991"),
            Some((Some("99123"), Some("9912325000"), "어느도 어느읍"))
        );
        assert_eq!(said("999980"), Some((None, None, "어느도 일원")));
        assert_eq!(said("999970"), Some((None, None, "어느도 일대")));
        assert_eq!(said("999960"), None, "no words: the export refuses it");
        assert_eq!(book.len(), 4);
        assert_eq!(
            book.hierarchy("999991")
                .and_then(|place| place.parent.clone()),
            Some(("999990".to_owned(), ParentMethod::InferredCodeScheme))
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn a_detail_speaks_only_for_a_complex_the_list_lacks() -> anyhow::Result<()> {
        let detail = |code: &str| json!({"result": {"data": {"danji_cd": code, "addr_cd": "9945600000", "danji_loc": "다른도"}}});
        let root = bronze(&[
            (
                LIST_SLUG,
                "page-1.json",
                list(
                    &json!([{"danji_cd": "999990", "addr_cd": "9912300000", "danji_loc": "어느도"}]),
                ),
            ),
            (DETAIL_SLUG, "complex=999990/page-1.json", detail("999990")),
            (DETAIL_SLUG, "complex=999980/page-1.json", detail("999980")),
        ])?;

        let book = read_address_book(&root)?;

        assert_eq!(
            book.get("999990")
                .and_then(|address| address.sigungu_code()),
            Some("99123")
        );
        assert_eq!(
            book.get("999980")
                .and_then(|address| address.sigungu_code()),
            Some("99456")
        );
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn an_answer_of_another_shape_is_refused() -> anyhow::Result<()> {
        let whole = list(&json!([]));
        for (answers, told) in [
            (
                vec![(LIST_SLUG, "page-1.json", json!({"result": {}}))],
                "/result/dataList",
            ),
            (
                vec![
                    (LIST_SLUG, "page-1.json", whole.clone()),
                    (
                        DETAIL_SLUG,
                        "page-1.json",
                        json!({"result": {"data": {"danji_cd": ""}}}),
                    ),
                ],
                "/result/data",
            ),
            (
                vec![
                    (LIST_SLUG, "a.json", whole.clone()),
                    (LIST_SLUG, "b.json", whole),
                ],
                "ambiguous",
            ),
        ] {
            let root = bronze(&answers)?;
            let error = read_address_book(&root)
                .err()
                .map(|error| format!("{error:#}"));
            assert!(
                error.as_deref().is_some_and(|error| error.contains(told)),
                "{told}: {error:?}"
            );
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }
}
