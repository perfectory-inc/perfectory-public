//! `if-match` — the listing version the caller saw (optimistic concurrency).
//!
//! A broker's edit sends the version it read; an admin's approve or reject sends the version it
//! reviewed, so a listing edited after the review is not approved as it was seen (NV-12: an edit
//! while `PendingReview` is allowed and bumps the version).

use axum::http::{HeaderMap, StatusCode};

use crate::http::problem::{problem, ProblemResponse};

/// The version in the `if-match` header (a bare integer, or one in `ETag` quotes).
///
/// # Errors
///
/// 400 `validation` when the header is missing, not ASCII or not an integer.
pub fn parse_if_match_header(headers: &HeaderMap) -> Result<i64, ProblemResponse> {
    let header_value = headers.get("if-match").ok_or_else(|| {
        problem(
            "validation",
            "if-match header 가 필요해요 (OCC)",
            StatusCode::BAD_REQUEST,
            Some("미일치 시 stale 한 응답 위 덮어쓰기 위험".to_owned()),
        )
    })?;
    let s = header_value.to_str().map_err(|_| {
        problem(
            "validation",
            "if-match header 가 ASCII 가 아니에요",
            StatusCode::BAD_REQUEST,
            None,
        )
    })?;
    // ETag-style 따옴표 strip.
    let trimmed = s.trim().trim_matches('"');
    trimmed.parse::<i64>().map_err(|e| {
        problem(
            "validation",
            "if-match header 는 정수 version 이어야 해요",
            StatusCode::BAD_REQUEST,
            Some(e.to_string()),
        )
    })
}

/// Refuses when the listing's `current` version is not the one the caller `seen`.
///
/// # Errors
///
/// 409 `version-conflict`.
pub fn require_seen_version(seen: i64, current: i64) -> Result<(), ProblemResponse> {
    if seen == current {
        return Ok(());
    }
    Err(problem(
        "version-conflict",
        "동시 수정 충돌 — 다시 불러오세요",
        StatusCode::CONFLICT,
        Some(format!("if-match={seen}, current_version={current}")),
    ))
}
