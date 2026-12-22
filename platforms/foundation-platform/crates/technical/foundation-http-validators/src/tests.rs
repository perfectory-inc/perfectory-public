use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderMap, Request, StatusCode},
    middleware::from_fn,
    response::IntoResponse,
    routing::get,
    Router,
};
use tower::ServiceExt;

use super::{unchanged, validate};

fn app() -> Router {
    Router::new()
        .route("/page", get(|| async { "{\"listings\":[]}" }))
        .route(
            "/named",
            get(|headers: HeaderMap| async move {
                unchanged(&headers, "\"7\"")
                    .unwrap_or_else(|| ([(header::ETAG, "\"7\"")], "computed").into_response())
            }),
        )
        .route("/gone", get(|| async { StatusCode::SERVICE_UNAVAILABLE }))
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
async fn an_answer_whose_tag_its_handler_names_keeps_it() -> anyhow::Result<()> {
    let first = ask("/named", None).await?;
    assert_eq!(first.headers()[header::ETAG], "\"7\"");
    assert_eq!(first.headers()[header::CACHE_CONTROL], "no-cache");
    let again = ask("/named", Some("W/\"7\"")).await?;
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(again.headers()[header::CACHE_CONTROL], "no-cache");
    assert_eq!(ask("/named", Some("\"6\"")).await?.status(), StatusCode::OK);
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
