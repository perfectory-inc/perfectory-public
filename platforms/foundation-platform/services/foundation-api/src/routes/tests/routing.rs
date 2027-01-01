//! What is served, to whom, and what is not.

use anyhow::Context as _;
use axum::http::HeaderValue;

use super::*;

/// The login server's configuration is the only place a role is made: a door naming one it does not have would open to
/// nobody.
#[test]
fn the_roles_of_the_doors_are_the_ones_the_project_has() -> anyhow::Result<()> {
    let project: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        "../../../identity-platform/config/member-applications.v1.json",
    )?)?;
    assert_eq!(project["roles"], serde_json::to_value(crate::roles::ALL)?);
    Ok(())
}

async fn get(uri: &str, token: Option<&str>) -> anyhow::Result<(StatusCode, serde_json::Value)> {
    let mut request = Request::builder().uri(uri);
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app(&AppState::for_test()?)?
        .oneshot(request.body(Body::empty())?)
        .await?;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or_default()))
}

#[tokio::test]
async fn the_pipeline_graph_is_served_to_any_of_staff() -> anyhow::Result<()> {
    let uri = "/catalog/v1/pipeline-graph";
    assert_eq!(get(uri, None).await?.0, StatusCode::UNAUTHORIZED);
    let (status, graph) = get(uri, Some("1:BrokerVerifier")).await?;
    assert_eq!(status, StatusCode::OK);
    let edge = graph["edges"][0].as_object().context("an edge")?;
    assert_eq!(edge.len(), 3, "{edge:?}");
    assert!(graph["nodes"][0]["title"].is_string());
    Ok(())
}

#[tokio::test]
async fn the_pipeline_graph_a_browser_has_is_not_sent_again() -> anyhow::Result<()> {
    let router = app(&AppState::for_test()?)?;
    let ask = |token: Option<&str>, has: Option<&HeaderValue>| {
        let mut request = Request::builder().uri("/catalog/v1/pipeline-graph");
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if let Some(has) = has {
            request = request.header(header::IF_NONE_MATCH, has);
        }
        let router = router.clone();
        async move { anyhow::Ok(router.oneshot(request.body(Body::empty())?).await?) }
    };
    let first = ask(Some("1:BrokerVerifier"), None).await?;
    let tag = first.headers()[header::ETAG].clone();
    let again = ask(Some("1:BrokerVerifier"), Some(&tag)).await?;
    assert_eq!(again.status(), StatusCode::NOT_MODIFIED);
    let stranger = ask(None, Some(&tag)).await?;
    assert_eq!(stranger.status(), StatusCode::UNAUTHORIZED);
    Ok(())
}

#[tokio::test]
async fn the_data_catalog_opens_to_who_works_on_data_alone() -> anyhow::Result<()> {
    for path in ["search", "lanes"] {
        let uri = format!("/data-catalog/v1/{path}");
        assert_eq!(get(&uri, Some("1:LaneOperator")).await?.0, StatusCode::OK);
        assert_eq!(get(&uri, Some("1:Admin")).await?.0, StatusCode::OK);
        let (status, refusal) = get(&uri, Some("1:BrokerVerifier")).await?;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(refusal["code"], "role_missing");
    }
    let (status, refusal) = get("/data-catalog/v1/search?count=51", Some("1:Admin")).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(refusal["violations"][0]["field"], "count");
    let unknown = "/data-catalog/v1/entity?urn=not-a-node";
    assert_eq!(
        get(unknown, Some("1:Admin")).await?.0,
        StatusCode::NOT_FOUND
    );
    Ok(())
}

/// The catalog reads over `catalog.parcel`, `catalog.building` and `catalog.building_unit` are
/// retired: the R2 edge serves those facts, and the tables are dropped once no
/// release reads them. A route coming back would read a table that is gone, so each must stay 404.
#[tokio::test]
async fn retired_postgres_copy_routes_are_not_mounted() -> anyhow::Result<()> {
    let id = uuid::Uuid::now_v7();
    let pnu = "9999900101100010000";
    for uri in [
        format!("/catalog/v1/parcels/{id}"),
        format!("/catalog/v1/parcels/{id}/kind"),
        format!("/catalog/v1/parcels/by-pnu/{pnu}/buildings"),
        format!("/catalog/v1/parcels/by-pnu/{pnu}/units"),
        format!("/catalog/v1/buildings/{id}"),
        format!("/catalog/v1/buildings/{id}/units"),
        "/catalog/v1/buildings/by-register-pk/1-1".to_owned(),
        "/catalog/v1/complexes".to_owned(),
        format!("/catalog/v1/complexes/{id}"),
    ] {
        let (status, _) = get(&uri, Some("1:Admin")).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    Ok(())
}
