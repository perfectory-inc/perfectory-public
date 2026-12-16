//! `LandUseType` — 지목 (공간정보관리법 시행령 제58조의 28종).
//!
//! The categories come from the one table,
//! `platforms/foundation-platform/config/land-categories.contract.json` (SSOT item 14). A value
//! is the category's legal name: the word the cadastral source writes and the screen shows.

use std::fmt;
use std::str::FromStr;
use std::sync::LazyLock;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use utoipa::openapi::schema::{ObjectBuilder, Schema, Type};
use utoipa::openapi::RefOr;
use utoipa::{PartialSchema, ToSchema};

/// The 지목 table as the platform declares it.
pub const LAND_CATEGORIES_CONTRACT: &str = include_str!(
    "../../../../../platforms/foundation-platform/config/land-categories.contract.json"
);

#[derive(Deserialize)]
struct Contract<'a> {
    #[serde(borrow)]
    categories: Vec<Category<'a>>,
}

#[derive(Deserialize)]
struct Category<'a> {
    name: &'a str,
}

static CATEGORIES: LazyLock<Result<Vec<LandUseType>, String>> = LazyLock::new(|| {
    serde_json::from_str::<Contract<'static>>(LAND_CATEGORIES_CONTRACT)
        .map(|contract| {
            contract
                .categories
                .into_iter()
                .map(|category| LandUseType(category.name))
                .collect()
        })
        .map_err(|error| error.to_string())
});

/// 지목 하나 (the table's legal name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LandUseType(&'static str);

/// `LandUseType` 파싱 에러.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LandUseTypeError {
    /// Not a legal name in the table.
    #[error(
        "unknown land_use_type: '{0}' (expected a 지목 name from land-categories.contract.json)"
    )]
    Unknown(String),
}

impl LandUseType {
    /// Every category, in the table's (legal) order.
    #[must_use]
    pub fn all() -> &'static [Self] {
        CATEGORIES.as_deref().unwrap_or(&[])
    }

    /// The legal name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.0
    }
}

impl fmt::Display for LandUseType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl FromStr for LandUseType {
    type Err = LandUseTypeError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::all()
            .iter()
            .copied()
            .find(|category| category.0 == s)
            .ok_or_else(|| LandUseTypeError::Unknown(s.to_owned()))
    }
}

impl Serialize for LandUseType {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for LandUseType {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        name.parse().map_err(serde::de::Error::custom)
    }
}

impl PartialSchema for LandUseType {
    fn schema() -> RefOr<Schema> {
        ObjectBuilder::new()
            .schema_type(Type::String)
            .description(Some("지목 (land-categories.contract.json 의 28종 이름)."))
            .enum_values(Some(Self::all().iter().map(|category| category.0)))
            .into()
    }
}

impl ToSchema for LandUseType {}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_table_holds_the_28_legal_categories() {
        assert!(CATEGORIES.is_ok(), "{CATEGORIES:?}");
        assert_eq!(LandUseType::all().len(), 28);
        assert_eq!(LandUseType::all()[8].as_str(), "공장용지");
    }

    #[test]
    fn every_name_round_trips() {
        for category in LandUseType::all() {
            assert_eq!(LandUseType::from_str(category.as_str()).unwrap(), *category);
        }
    }

    #[test]
    fn an_alias_or_unknown_word_is_not_a_stored_value() {
        for word in ["residential", "대지", "factory_site"] {
            assert_eq!(
                LandUseType::from_str(word).unwrap_err(),
                LandUseTypeError::Unknown(word.to_owned())
            );
        }
    }

    #[test]
    fn serde_uses_the_legal_name() {
        let value: LandUseType = "창고용지".parse().unwrap();
        let json = serde_json::to_string(&value).expect("serialize");
        assert_eq!(json, "\"창고용지\"");
        let back: LandUseType = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, value);
        assert!(serde_json::from_str::<LandUseType>("\"other\"").is_err());
    }
}
