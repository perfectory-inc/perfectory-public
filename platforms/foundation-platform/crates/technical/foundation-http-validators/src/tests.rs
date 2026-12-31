use std::sync::{
    atomic::{AtomicU32, Ordering},
    Arc,
};

use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    middleware::from_fn,
    routing::get,
    Router,
};
use tower::ServiceExt;

use super::{validate, validate_edition, validate_in};

fn app() -> Router {
    Router::new()
        .route("/page", get(|| async { "{\"listings\":[]}" }))
        .route("/gone", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
        .route(
            "/minute",
            get(|| async { ([(header::CACHE_CONTROL, "max-age=60")], "slow to change") }),
        )
        .layer(from_fn(validate))
}

async fn ask(path: &str, if_none_match: Option<&str>) -> anyhow::Result<axum::response::Response> {
    let mut request = Request::get(path);
    if let Some(tag) = if_none_match {
        request = request.header(header::IF_NONE_MATCH, tag);
    }
    Ok(app().oneshot(request.body(Body::empty())?).await?)
}

#[tokio::test]
async fn a_page_carries_its_tag_and_the_same_tag_asked_again_is_a_bodiless_304(
) -> anyhow::Result<()> {
    let first = ask("/page", None).await?;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()[header::CACHE_CONTROL], "no-cache");
    let tag = first.headers()[header::ETAG].to_str()?.to_owned();
    assert_eq!(tag.len(), 34);
    assert_eq!(
        to_bytes(first.into_body(), 1024).await?,
        "{\"listings\":[]}"
    );

    for asked in [tag.clone(), format!("W/{tag}"), format!("\"other\", {tag}")] {
        let again = ask("/page", Some(&asked)).await?;
        assert_eq!(again.status(), StatusCode::NOT_MODIFIED, "{asked}");
        assert_eq!(again.headers()[header::ETAG], tag.as_str());
        assert!(to_bytes(again.into_body(), 1024).await?.is_empty());
    }
    assert_eq!(
        ask("/page", Some("\"stale\"")).await?.status(),
        StatusCode::OK
    );
    Ok(())
}

#[tokio::test]
async fn an_answer_that_says_how_long_it_may_be_kept_says_so_unchanged_too() -> anyhow::Result<()> {
    let first = ask("/minute", None).await?;
    assert_eq!(first.headers()[header::CACHE_CONTROL], "max-age=60");
    let tag = first.headers()[header::ETAG].to_str()?.to_owned();

    let again = ask("/minute", Some(&tag)).await?;
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(again.headers()[header::CACHE_CONTROL], "max-age=60");
    Ok(())
}

#[tokio::test]
async fn an_error_is_never_kept() -> anyhow::Result<()> {
    let gone = ask("/gone", None).await?;
    assert_eq!(gone.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(gone.headers()[header::CACHE_CONTROL], "no-store");
    assert!(gone.headers().get(header::ETAG).is_none());
    Ok(())
}

/// 2026-12-25: an answer that took a second was computed again each time the edge asked whether it had changed.
#[tokio::test]
async fn an_answer_of_a_held_edition_is_not_made_again() -> anyhow::Result<()> {
    let made = Arc::new(AtomicU32::new(0));
    let ask = |edition: &'static str, uri: &'static str, held: Option<String>| {
        let made = Arc::clone(&made);
        let app = Router::new()
            .route(
                "/page",
                get(move || async move { made.fetch_add(1, Ordering::Relaxed).to_string() }),
            )
            .route_layer(from_fn(move |request, next| async move {
                validate_edition(edition, request, next).await
            }))
            .layer(from_fn(validate));
        async move {
            let mut request = Request::get(uri);
            if let Some(held) = held {
                request = request.header(header::IF_NONE_MATCH, held);
            }
            let answer = app.oneshot(request.body(Body::empty())?).await?;
            let tag = answer.headers()[header::ETAG].to_str()?.to_owned();
            anyhow::Ok((answer.status(), tag))
        }
    };
    let (status, tag) = ask("one", "/page?a=1", None).await?;
    assert_eq!(status, StatusCode::OK);
    let again = ask("one", "/page?a=1", Some(tag.clone())).await?;
    assert_eq!(again, (StatusCode::NOT_MODIFIED, tag.clone()));
    assert_eq!(made.load(Ordering::Relaxed), 1);
    for (edition, uri) in [("two", "/page?a=1"), ("one", "/page?a=2")] {
        let (status, other) = ask(edition, uri, Some(tag.clone())).await?;
        assert_eq!(status, StatusCode::OK, "{edition} {uri}");
        assert_ne!(other, tag);
    }
    Ok(())
}

/// The edge answers a 304 with the headers of the body it keeps: they would name the edition before.
#[tokio::test]
async fn the_same_body_in_another_edition_is_another_answer() -> anyhow::Result<()> {
    let ask = |edition: &'static str, held: Option<String>| async move {
        let app = Router::new()
            .route("/page", get(|| async { "the same" }))
            .layer(from_fn(move |request, next| async move {
                validate_in(edition, request, next).await
            }));
        let mut request = Request::get("/page");
        if let Some(held) = held {
            request = request.header(header::IF_NONE_MATCH, held);
        }
        let answer = app.oneshot(request.body(Body::empty())?).await?;
        let tag = answer.headers()[header::ETAG].to_str()?.to_owned();
        anyhow::Ok((answer.status(), tag))
    };
    let (_, first) = ask("209911-30", None).await?;
    let again = ask("209911-30", Some(first.clone())).await?;
    assert_eq!(again, (StatusCode::NOT_MODIFIED, first.clone()));
    let (status, second) = ask("209912-31", Some(first.clone())).await?;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(second, first);
    Ok(())
}
