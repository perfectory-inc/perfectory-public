//! The answers a lane finished: where a question says they lie, and what lies there.

use std::sync::atomic::Ordering;

use anyhow::{Context as _, Result};
use axum::body::{to_bytes, Body, Bytes};
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use tower::ServiceExt as _;

use super::service_on;
use crate::serving::shelf::whole;
use crate::serving::FACTORY_POINTS;

const POINTS: &str = "/v1/factories/points";

async fn ask(app: &Router, path: &str) -> Result<(StatusCode, HeaderMap, Bytes)> {
    let request = Request::get(path).body(Body::empty())?;
    let (parts, body) = app.clone().oneshot(request).await?.into_parts();
    Ok((parts.status, parts.headers, to_bytes(body, 1 << 20).await?))
}

/// Where the answer to `path` lies.
async fn told(app: &Router, path: &str) -> Result<String> {
    let (status, headers, _) = ask(app, path).await?;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        headers[header::CACHE_CONTROL],
        "no-store",
        "asked each time"
    );
    Ok(headers[header::LOCATION].to_str()?.to_owned())
}

/// The bytes under `location`, which whoever has them keeps.
async fn lies_at(app: &Router, location: &str) -> Result<Bytes> {
    let (status, headers, body) = ask(app, location).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(headers[header::CONTENT_ENCODING], "gzip");
    assert_eq!(
        headers[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert!(
        !headers.contains_key("Foundation-Parcel-Edition"),
        "kept for good, it is of every edition that names it"
    );
    let name = location.rsplit('/').next().context("no name")?;
    assert_eq!(headers[header::ETAG], format!("\"{name}\""));
    Ok(body)
}

#[tokio::test]
async fn a_finished_answer_is_given_as_it_lies() -> Result<()> {
    let (shelf, _, app) = service_on(vec![whole(FACTORY_POINTS, &[("all", "points")])]).await?;
    shelf.asked().await;
    let location = told(&app, POINTS).await?;
    assert!(shelf.asked().await.is_empty(), "the list lies in memory");
    assert_eq!(lies_at(&app, &location).await?, "points");
    assert_eq!(shelf.asked().await.len(), 1);
    Ok(())
}

/// One told where an answer lies may ask after the edition changed, or ask the other server, which has not yet.
#[tokio::test]
async fn an_answer_stays_where_it_was_told_to_lie() -> Result<()> {
    let (shelf, keeper, app) =
        service_on(vec![whole(FACTORY_POINTS, &[("all", "points")])]).await?;
    let first = told(&app, POINTS).await?;
    shelf
        .publish("second", vec![whole(FACTORY_POINTS, &[("all", "others")])])
        .await?;
    keeper.look().await;
    let second = told(&app, POINTS).await?;
    assert_eq!(lies_at(&app, &first).await?, "points");
    assert_eq!(lies_at(&app, &second).await?, "others");
    Ok(())
}

#[tokio::test]
async fn an_address_that_names_no_answer_is_told_so() -> Result<()> {
    let (shelf, _, app) = service_on(vec![whole(FACTORY_POINTS, &[("all", "points")])]).await?;
    let location = told(&app, POINTS).await?;
    let name = location.rsplit('/').next().context("no name")?;
    shelf.asked().await;
    for path in [
        format!("/v1/answers/parcel/{name}"),
        format!("/v1/answers/factory-points/{}", &name[1..]),
        format!("/v1/answers/factory-points/..%2F{name}"),
    ] {
        assert_eq!(ask(&app, &path).await?.0, StatusCode::NOT_FOUND, "{path}");
    }
    assert!(
        shelf.asked().await.is_empty(),
        "S3 is asked for answers alone"
    );
    let gone = format!("/v1/answers/factory-points/{}-1", "0".repeat(64));
    let (status, headers, _) = ask(&app, &gone).await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    Ok(())
}

#[tokio::test]
async fn an_answer_that_cannot_be_read_now_is_not_told_gone() -> Result<()> {
    let (shelf, _, app) = service_on(vec![whole(FACTORY_POINTS, &[("all", "points")])]).await?;
    let location = told(&app, POINTS).await?;
    shelf.refusing.store(true, Ordering::Relaxed);
    let (status, headers, _) = ask(&app, &location).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    Ok(())
}

/// An edition whose lane left no answer is a fault to be seen, not a country without factories.
#[tokio::test]
async fn an_edition_without_the_answer_refuses_the_question() -> Result<()> {
    let (_, _, app) = service_on(vec![]).await?;
    assert_eq!(ask(&app, POINTS).await?.0, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}
