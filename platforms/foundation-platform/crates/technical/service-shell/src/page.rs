//! A list, a page at a time.
// What `ToSchema` writes for a generic type.
#![allow(clippy::option_if_let_else)]

use std::{fmt::Display, str::FromStr};

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::problem::Problem;

/// The most a page holds.
const MOST: u16 = 50;

/// Which page of a list.
#[derive(Clone, Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// 한 쪽의 줄 수. 없으면 가장 많은 50.
    #[param(minimum = 1, maximum = 50)]
    pub page_size: Option<u16>,
    /// 앞 쪽의 `next_page_token`. 없으면 첫 쪽.
    pub page_token: Option<String>,
}

/// One page of a list.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Page<T> {
    /// 이 쪽의 줄.
    pub items: Vec<T>,
    /// 다음 쪽을 부르는 말. 마지막 쪽이면 null.
    #[schema(required = true)]
    pub next_page_token: Option<String>,
}

impl PageQuery {
    /// The id of the last row of the page before, none for the first page.
    ///
    /// # Errors
    /// The token is not one a page gave.
    pub fn after<Id: FromStr>(&self) -> Result<Option<Id>, Problem> {
        self.after_as(|token| token.parse().ok())
    }

    /// Where the page before ended, as `read` has it of the token, none for the first page.
    ///
    /// # Errors
    /// The token is not one a page gave.
    pub fn after_as<T>(&self, read: impl Fn(&str) -> Option<T>) -> Result<Option<T>, Problem> {
        self.page_token
            .as_deref()
            .map(|token| {
                read(token).ok_or_else(|| {
                    Problem::new(
                        StatusCode::BAD_REQUEST,
                        "bad_page_token",
                        "다음 쪽을 부르는 말이 맞지 않습니다.",
                    )
                })
            })
            .transpose()
    }

    /// How many rows to read: one more than the page holds, which tells [`Self::page`] that another follows.
    #[must_use]
    pub fn read(&self) -> i64 {
        i64::from(self.size()) + 1
    }

    /// The page of `rows`, the [`Self::read`] rows after [`Self::after`]; `at` says where a row is in the list.
    #[must_use]
    pub fn page<T, At: Display>(&self, mut rows: Vec<T>, at: impl Fn(&T) -> At) -> Page<T> {
        let size = usize::from(self.size());
        let more = rows.len() > size;
        rows.truncate(size);
        Page {
            next_page_token: rows
                .last()
                .filter(|_| more)
                .map(|last| at(last).to_string()),
            items: rows,
        }
    }

    fn size(&self) -> u16 {
        self.page_size.unwrap_or(MOST).clamp(1, MOST)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn a_page_names_the_next_only_when_a_row_is_left() {
        let ids = [Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3)];
        let query = PageQuery {
            page_size: Some(2),
            page_token: None,
        };
        assert_eq!(query.read(), 3);
        let page = query.page(ids.to_vec(), |id| *id);
        assert_eq!(page.items, ids[..2]);
        assert_eq!(page.next_page_token, Some(ids[1].to_string()));
        let last = query.page(ids[2..].to_vec(), |id| *id);
        assert_eq!(last.items, ids[2..]);
        assert_eq!(last.next_page_token, None);
    }

    #[test]
    fn a_page_is_never_larger_than_the_most_nor_empty() {
        let read = |page_size| {
            PageQuery {
                page_size,
                page_token: None,
            }
            .read()
        };
        assert_eq!(read(None), 51);
        assert_eq!(read(Some(0)), 2);
        assert_eq!(read(Some(9_000)), 51);
    }

    #[test]
    fn a_token_no_page_gave_is_refused() -> Result<(), Problem> {
        let after = |token: &str| {
            PageQuery {
                page_size: None,
                page_token: Some(token.to_owned()),
            }
            .after()
        };
        assert!(after("1 OR 1=1").is_err());
        assert_eq!(
            after("00000000-0000-0000-0000-000000000002")?,
            Some(Uuid::from_u128(2))
        );
        Ok(())
    }
}
