//! Where an industrial complex sits in ILIS's tree (coordinator 2026-12-18).
//!
//! ILIS lists a complex's parts as complexes of their own (`126010 명지·녹산국가단지` → `126011
//! 명지·녹산(녹산지구)` → `12601A 녹산지구(산업단지)`). It states each row's level (`sub_dan`) and has a
//! parent field (`danji_up_cd`) it leaves empty. The parent follows the owner's rule for every
//! derived fact (2026-12-09): the official value first, otherwise an inference marked as one, and
//! the official value replaces the inference by itself the day the source fills it. The methods are
//! `lakehouse_domain::INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES`, which says why each holds.

use std::collections::BTreeMap;

/// How a parent is known: one of `INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParentMethod {
    /// ILIS names the parent (`danji_up_cd`).
    Official,
    /// A level-1 code is a level-0 code's five leading characters and a digit 1-9.
    InferredCodeScheme,
}

impl ParentMethod {
    /// The method's wire value.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Official => "official",
            Self::InferredCodeScheme => "inferred_code_scheme",
        }
    }

    /// The method a wire value names, or `None` for a value outside the list.
    #[must_use]
    pub fn from_wire(value: &str) -> Option<Self> {
        [Self::Official, Self::InferredCodeScheme]
            .into_iter()
            .find(|method| method.wire_name() == value)
    }
}

/// What ILIS says of one complex's place in its tree, as read from a list or detail row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceHierarchyRecord {
    /// `danji_cd`.
    pub official_complex_code: String,
    /// `sub_dan`, verbatim.
    pub level: Option<String>,
    /// `danji_up_cd`, verbatim.
    pub parent_code: Option<String>,
}

/// One complex's place in the tree.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ComplexHierarchy {
    /// `sub_dan` when it is a single digit.
    pub level: Option<i32>,
    /// The parent's code and how it is known.
    pub parent: Option<(String, ParentMethod)>,
}

/// Each complex's place in the tree, keyed by code; a complex ILIS says nothing of is absent.
#[must_use]
pub fn resolve_complex_hierarchy(
    records: &[SourceHierarchyRecord],
) -> BTreeMap<String, ComplexHierarchy> {
    let levels: BTreeMap<&str, Option<i32>> = records
        .iter()
        .map(|record| {
            (
                record.official_complex_code.trim(),
                level(record.level.as_deref()),
            )
        })
        .collect();
    records
        .iter()
        .map(|record| {
            let code = record.official_complex_code.trim();
            let level = levels.get(code).copied().flatten();
            let official = record
                .parent_code
                .as_deref()
                .map(str::trim)
                .filter(|parent| !parent.is_empty() && *parent != code)
                .map(|parent| (parent.to_owned(), ParentMethod::Official));
            let inferred = || {
                let (prefix, last) = code.split_at_checked(5)?;
                let part = level == Some(1) && matches!(last.as_bytes(), [b'1'..=b'9']);
                let parent = format!("{prefix}0");
                (part && levels.get(parent.as_str()).copied().flatten() == Some(0))
                    .then_some((parent, ParentMethod::InferredCodeScheme))
            };
            let parent = official.or_else(inferred);
            (code.to_owned(), ComplexHierarchy { level, parent })
        })
        .collect()
}

fn level(raw: Option<&str>) -> Option<i32> {
    match raw.map(str::trim)?.as_bytes() {
        [digit @ b'0'..=b'9'] => Some(i32::from(digit - b'0')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(code: &str, level: Option<&str>, parent: Option<&str>) -> SourceHierarchyRecord {
        SourceHierarchyRecord {
            official_complex_code: code.to_owned(),
            level: level.map(str::to_owned),
            parent_code: parent.map(str::to_owned),
        }
    }

    fn parent(
        tree: &BTreeMap<String, ComplexHierarchy>,
        code: &str,
    ) -> Option<(String, ParentMethod)> {
        tree.get(code).and_then(|entry| entry.parent.clone())
    }

    #[test]
    fn a_part_is_read_under_its_complex_and_a_parts_part_under_nothing() {
        let tree = resolve_complex_hierarchy(&[
            row("999990", Some("0"), None),
            row("999991", Some("1"), None),
            row("999992", Some("1"), None),
            row("99999A", Some("2"), None),
        ]);
        assert_eq!(
            tree["999990"],
            ComplexHierarchy {
                level: Some(0),
                parent: None
            }
        );
        assert_eq!(
            parent(&tree, "999991"),
            Some(("999990".to_owned(), ParentMethod::InferredCodeScheme))
        );
        assert_eq!(
            tree["99999A"],
            ComplexHierarchy {
                level: Some(2),
                parent: None
            }
        );
    }

    #[test]
    fn the_official_parent_wins_over_the_inference() {
        let tree = resolve_complex_hierarchy(&[
            row("999990", Some("0"), None),
            row("999991", Some("1"), Some(" 999990 ")),
            row("99999A", Some("2"), Some("999991")),
        ]);
        assert_eq!(
            parent(&tree, "999991"),
            Some(("999990".to_owned(), ParentMethod::Official))
        );
        assert_eq!(
            parent(&tree, "99999A"),
            Some(("999991".to_owned(), ParentMethod::Official))
        );
    }

    #[test]
    fn no_parent_is_inferred_without_a_level_zero_head_or_a_level() {
        let tree = resolve_complex_hierarchy(&[
            row("999981", Some("1"), None),
            row("999970", Some("1"), None),
            row("999971", Some("1"), None),
            row("999961", None, None),
            row("999960", Some("0"), None),
            row("999950", Some("0"), Some("999950")),
        ]);
        for code in ["999981", "999971", "999961", "999950"] {
            assert_eq!(parent(&tree, code), None, "{code}");
        }
        assert_eq!(tree["999961"].level, None);
    }

    #[test]
    fn every_method_has_one_wire_name_in_the_contract_list() {
        let names: Vec<_> = [ParentMethod::Official, ParentMethod::InferredCodeScheme]
            .into_iter()
            .map(ParentMethod::wire_name)
            .collect();
        assert_eq!(
            names,
            lakehouse_domain::INDUSTRIAL_COMPLEX_PARENT_METHOD_WIRE_VALUES
        );
        assert!(names
            .iter()
            .all(|name| ParentMethod::from_wire(name).is_some()));
        assert_eq!(ParentMethod::from_wire("guessed"), None);
    }
}
