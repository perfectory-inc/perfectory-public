//! `ListingTitle` — 매물 제목 값 객체.
//!
//! Spec § 5.1 listing 테이블 `title varchar(200) not null`.
//! 빈 문자열 거부 + ≤[`ListingTitle::MAX_CHARS`]자. 글자(Unicode scalar) 수로 센다: `varchar(n)` 도,
//! `OpenAPI` `maxLength` 도 글자 수다. 한도는 여기 하나이고 `OpenAPI` 를 거쳐 화면이 읽는다(SSOT 27).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 매물 제목.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ListingTitle(String);

/// `ListingTitle` 검증 에러.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ListingTitleError {
    /// 빈 문자열 (또는 공백만).
    #[error("listing title cannot be empty")]
    Empty,
    /// [`ListingTitle::MAX_CHARS`]자 초과 (`varchar(200)` 매핑 한도).
    #[error(
        "listing title exceeds {} chars (got {actual})",
        ListingTitle::MAX_CHARS
    )]
    TooLong {
        /// 실제 글자 수.
        actual: usize,
    },
}

impl ListingTitle {
    /// 제목 최대 글자 수.
    pub const MAX_CHARS: usize = 200;

    /// trim + 빈/길이 검증 후 생성.
    ///
    /// # Errors
    /// trim 후 빈 → `Empty`. 200자 초과 → `TooLong`.
    pub fn try_new(s: &str) -> Result<Self, ListingTitleError> {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return Err(ListingTitleError::Empty);
        }
        let actual = trimmed.chars().count();
        if actual > Self::MAX_CHARS {
            return Err(ListingTitleError::TooLong { actual });
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// 내부 문자열 (trim 적용됨).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ListingTitle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for ListingTitle {
    type Err = ListingTitleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::try_new(s)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;

    #[test]
    fn typical_korean_title() {
        let t = ListingTitle::try_new("SYNTHETIC-CITY industrial parcel").expect("valid");
        assert_eq!(t.as_str(), "SYNTHETIC-CITY industrial parcel");
    }

    #[test]
    fn trims_whitespace() {
        let t = ListingTitle::try_new("  공장 임대  ").expect("trim");
        assert_eq!(t.as_str(), "공장 임대");
    }

    #[test]
    fn rejects_empty() {
        let err = ListingTitle::try_new("").unwrap_err();
        assert!(matches!(err, ListingTitleError::Empty));
    }

    #[test]
    fn rejects_whitespace_only() {
        let err = ListingTitle::try_new("   ").unwrap_err();
        assert!(matches!(err, ListingTitleError::Empty));
    }

    #[test]
    fn accepts_exactly_200_chars() {
        let s = "X".repeat(200);
        let t = ListingTitle::try_new(&s).expect("200 ok");
        assert_eq!(t.as_str().len(), 200);
    }

    #[test]
    fn rejects_201_chars() {
        let s = "X".repeat(201);
        let err = ListingTitle::try_new(&s).unwrap_err();
        assert!(matches!(err, ListingTitleError::TooLong { actual: 201 }));
    }

    #[test]
    fn counts_korean_by_chars_not_bytes() {
        // 200 한글 = 600 UTF-8 bytes: the form counts 200 and lets it through, so must we.
        ListingTitle::try_new(&"가".repeat(200)).expect("200 chars ok");
        let err = ListingTitle::try_new(&"가".repeat(201)).unwrap_err();
        assert!(matches!(err, ListingTitleError::TooLong { actual: 201 }));
    }

    #[test]
    fn display_round_trips() {
        let t = ListingTitle::try_new("창고 임대").expect("ok");
        assert_eq!(format!("{t}"), "창고 임대");
    }

    #[test]
    fn from_str_round_trips() {
        let t = ListingTitle::from_str("산업용지 매매").expect("ok");
        assert_eq!(t.as_str(), "산업용지 매매");
    }
}
