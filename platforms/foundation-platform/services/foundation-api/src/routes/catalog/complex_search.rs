//! `GET /catalog/v1/complexes` — one filtered, ordered page of the canonical collection.
//!
//! Split from `routes/catalog.rs` because that file is the whole Catalog surface and was already
//! near this workspace's 1,500-line ceiling. What lives here is the parameter translation and the
//! handler; the bounds themselves live in `catalog_application::complex_search`, and the response
//! mapping stays with the other Catalog DTO mappers in the parent module.

use std::collections::HashMap;

use anyhow::Error;
use axum::extract::State;
use catalog_application::complex_search::{
    parse_development_stage_filter, ComplexSearchPaging, ComplexSearchQuery,
    ComplexSearchQueryError, ComplexSearchSort, ComplexSearchText, SidoCodeFilter,
};
use catalog_application::ports::CatalogRepository;
use foundation_contracts::catalog::{
    IndustrialComplexListResponse, IndustrialComplexSidoFacetEntry,
};
use serde::Deserialize;
use service_shell::{Json, Problem, Query};

use super::{
    super::{bad_query, Answer},
    industrial_complex_list_response,
};
use crate::state::AppState;

/// Query parameters for `GET /catalog/v1/complexes`.
///
/// Names follow the repository's paged collections: `page` is zero-indexed,
/// `size` defaults to 20 and is capped at 100, and a multi-valued filter arrives comma-separated.
/// A second spelling of the same idea on a sibling collection is a thing callers get wrong.
#[derive(Debug, Deserialize)]
pub struct ListComplexesQuery {
    /// Substring the complex name or the official complex code must contain.
    pub q: Option<String>,
    /// Two-digit province code the complex's resolved address falls in.
    pub sido_code: Option<String>,
    /// Development stage filter, comma-separated (e.g. `"preparing,compensating"`).
    pub development_stage: Option<String>,
    /// Zero-indexed page number (default `0`).
    pub page: Option<u32>,
    /// Page size (default `20`, maximum `100`).
    pub size: Option<u32>,
    /// Order: `name_asc` (default) | `area_desc` | `official_complex_code_asc`.
    pub sort: Option<String>,
}

impl ListComplexesQuery {
    /// Translates the wire parameters into a bounded repository query.
    ///
    /// Every bound lives in `catalog_application::complex_search`, so this function cannot admit a
    /// value the repository query would then have to defend against.
    fn into_search_query(self) -> Result<ComplexSearchQuery, ComplexSearchQueryError> {
        Ok(ComplexSearchQuery {
            text: self
                .q
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(ComplexSearchText::try_new)
                .transpose()?,
            sido_code: self
                .sido_code
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(SidoCodeFilter::try_new)
                .transpose()?,
            development_stages: self
                .development_stage
                .as_deref()
                .map(parse_development_stage_filter)
                .transpose()?
                .unwrap_or_default(),
            paging: ComplexSearchPaging::try_new(self.page, self.size)?,
            sort: self
                .sort
                .as_deref()
                .filter(|value| !value.is_empty())
                .map(ComplexSearchSort::from_wire)
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

/// The parameter that does not read, never the value sent.
fn refusal(error: &ComplexSearchQueryError) -> Problem {
    let (field, says) = match error {
        ComplexSearchQueryError::BlankText => ("q", "빈칸만으로는 찾지 못합니다."),
        ComplexSearchQueryError::InvalidSidoCode(_) => ("sido_code", "숫자 두 자리입니다."),
        ComplexSearchQueryError::PageSizeOutOfRange(_) => ("size", "1에서 100까지입니다."),
        ComplexSearchQueryError::UnknownSort(_) => ("sort", "그런 차례가 없습니다."),
        ComplexSearchQueryError::UnknownDevelopmentStage(_) => {
            ("development_stage", "그런 단계가 없습니다.")
        }
    };
    bad_query(field, says)
}

#[utoipa::path(
    get,
    path = "/catalog/v1/complexes",
    operation_id = "listComplexes",
    params(
        ("q" = Option<String>, Query, description = "Substring of the complex name or official complex code"),
        ("sido_code" = Option<String>, Query, description = "Two-digit province code", min_length = 2, max_length = 2, pattern = "^[0-9]{2}$"),
        ("development_stage" = Option<String>, Query, description = "Comma-separated development stage filter: site_completed (조성완료), site_in_progress (조성중), preparing (준비중), compensating (보상중)"),
        ("page" = Option<u32>, Query, description = "Zero-indexed page number (default 0)"),
        ("size" = Option<u32>, Query, description = "Page size (default 20, maximum 100)", minimum = 1, maximum = 100),
        ("sort" = Option<String>, Query, description = "name_asc (default) | area_desc | official_complex_code_asc")
    ),
    responses(
        (status = 200, body = IndustrialComplexListResponse)
    )
)]
pub async fn list_complexes(
    State(state): State<AppState>,
    Query(query): Query<ListComplexesQuery>,
) -> Answer<Json<IndustrialComplexListResponse>> {
    let query = query.into_search_query().map_err(|error| refusal(&error))?;
    let page = state
        .catalog_repo
        .search_complexes(&query)
        .await
        .map_err(Error::new)?;
    let complex_ids = page
        .rows
        .iter()
        .map(|complex| complex.id)
        .collect::<Vec<_>>();
    let gold_pointers = state
        .industrial_complex_gold_pointer_reader
        .list_industrial_complex_gold_pointers(&complex_ids)
        .await
        .map_err(Error::new)?
        .into_iter()
        .map(|pointer| (pointer.complex_id, pointer))
        .collect::<HashMap<_, _>>();
    let sido_facet = state
        .catalog_repo
        .complex_sido_facet()
        .await
        .map_err(Error::new)?
        .into_iter()
        .map(|entry| IndustrialComplexSidoFacetEntry {
            sido_code: entry.sido_code,
            sido_name: entry.sido_name,
            complex_count: entry.complex_count,
        })
        .collect();

    Ok(Json(IndustrialComplexListResponse {
        complexes: industrial_complex_list_response(page.rows, gold_pointers),
        total: page.total,
        page: query.paging.page(),
        size: query.paging.size(),
        has_next: query.paging.has_next(page.total),
        sido_facet,
    }))
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Query parameters as a browser would send them, before validation.
    fn list_query(
        q: Option<&str>,
        sido_code: Option<&str>,
        development_stage: Option<&str>,
        page: Option<u32>,
        size: Option<u32>,
        sort: Option<&str>,
    ) -> ListComplexesQuery {
        ListComplexesQuery {
            q: q.map(ToOwned::to_owned),
            sido_code: sido_code.map(ToOwned::to_owned),
            development_stage: development_stage.map(ToOwned::to_owned),
            page,
            size,
            sort: sort.map(ToOwned::to_owned),
        }
    }

    #[test]
    fn refuses_a_page_size_past_the_bound() {
        // What this prevents: one request pulling the whole canonical table (1,448 rows) plus a
        // Gold-pointer lookup per row. Disabling experiment: remove the `size > MAX_PAGE_SIZE` arm
        // in `ComplexSearchPaging::try_new` and this assertion goes red — the query builds instead.
        let error = list_query(None, None, None, None, Some(100_000), None)
            .into_search_query()
            .expect_err("100000 rows is not a page");
        assert_eq!(error, ComplexSearchQueryError::PageSizeOutOfRange(100_000));

        let accepted = list_query(None, None, None, None, Some(100), None)
            .into_search_query()
            .expect("100 is the documented maximum");
        assert_eq!(accepted.paging.size(), 100);
    }

    #[test]
    fn defaults_follow_the_listing_search() {
        let query = list_query(None, None, None, None, None, None)
            .into_search_query()
            .expect("an unparameterized request is valid");

        assert_eq!(query.paging.page(), 0);
        assert_eq!(query.paging.size(), 20);
        assert_eq!(query.sort.wire_name(), "name_asc");
        assert!(query.text.is_none());
        assert!(query.sido_code.is_none());
        assert!(query.development_stages.is_empty());
    }

    #[test]
    fn carries_a_korean_word_into_an_escaped_pattern() {
        let query = list_query(Some(" 반월 "), None, None, None, None, None)
            .into_search_query()
            .expect("a korean word is a word");
        let text = query.text.expect("q was stated");
        assert_eq!(text.as_str(), "반월");
        assert_eq!(text.contains_pattern(), "%반월%");
    }

    #[test]
    fn refuses_parameters_it_cannot_answer() {
        // Each of these would otherwise become "no results", which reads as "there are none"
        // rather than "you asked for something this route does not serve".
        assert_eq!(
            list_query(None, Some("411"), None, None, None, None)
                .into_search_query()
                .expect_err("three digits is not a province code"),
            ComplexSearchQueryError::InvalidSidoCode("411".to_owned())
        );
        assert_eq!(
            list_query(
                None,
                None,
                Some("site_completed,sold_out"),
                None,
                None,
                None
            )
            .into_search_query()
            .expect_err("sold_out is not a stage"),
            ComplexSearchQueryError::UnknownDevelopmentStage("sold_out".to_owned())
        );
        assert_eq!(
            list_query(None, None, None, None, None, Some("price_asc"))
                .into_search_query()
                .expect_err("this collection has no price"),
            ComplexSearchQueryError::UnknownSort("price_asc".to_owned())
        );
        assert_eq!(
            list_query(Some("   "), None, None, None, None, None)
                .into_search_query()
                .expect_err("whitespace is not a search word"),
            ComplexSearchQueryError::BlankText
        );
    }

    #[test]
    fn an_empty_q_is_the_same_request_as_no_q() {
        // A search box that has been cleared sends `q=`. That is "no filter", not "match nothing".
        let query = list_query(Some(""), Some(""), None, None, None, Some(""))
            .into_search_query()
            .expect("empty parameters are absent parameters");
        assert!(query.text.is_none());
        assert!(query.sido_code.is_none());
        assert_eq!(query.sort.wire_name(), "name_asc");
    }
}
