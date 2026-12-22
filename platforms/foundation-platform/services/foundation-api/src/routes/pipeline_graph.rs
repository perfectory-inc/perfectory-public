//! Foundation Platform pipeline graph HTTP handler.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Serialize;
use serde_json::Value as JsonValue;

const PIPELINE_GRAPH_REGISTRY_PATH_ENV: &str =
    foundation_shared_kernel::settings::names::PIPELINE_GRAPH_REGISTRY_PATH;
const DEFAULT_PIPELINE_GRAPH_REGISTRY_PATH: &str = "docs/catalog/pipeline-graph.v1.json";

static PIPELINE_GRAPH_ARTIFACTS: OnceLock<Result<PipelineGraphArtifacts, String>> = OnceLock::new();

pub async fn get_pipeline_graph() -> Result<Json<&'static JsonValue>, PipelineGraphError> {
    Ok(Json(&pipeline_graph_artifacts()?.registry))
}

fn pipeline_graph_artifacts() -> Result<&'static PipelineGraphArtifacts, PipelineGraphError> {
    match PIPELINE_GRAPH_ARTIFACTS.get_or_init(load_pipeline_graph_artifacts_from_env) {
        Ok(artifacts) => Ok(artifacts),
        Err(message) => Err(PipelineGraphError {
            message: message.to_owned(),
        }),
    }
}

/// The pipeline graph as the release ships it.
///
/// What the data catalog's search and entity routes read.
///
/// # Errors
///
/// Returns why the graph file could not be read or is not JSON.
pub fn registry() -> Result<&'static JsonValue, String> {
    pipeline_graph_artifacts()
        .map(|artifacts| &artifacts.registry)
        .map_err(|error| error.message)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PipelineGraphArtifacts {
    registry: JsonValue,
}

fn load_pipeline_graph_artifacts_from_env() -> Result<PipelineGraphArtifacts, String> {
    let registry_path = artifact_path_from(
        crate::environment::lookup(PIPELINE_GRAPH_REGISTRY_PATH_ENV).as_deref(),
        DEFAULT_PIPELINE_GRAPH_REGISTRY_PATH,
    );
    load_pipeline_graph_artifacts_from_path(&registry_path)
}

fn load_pipeline_graph_artifacts_from_path(
    registry_path: &Path,
) -> Result<PipelineGraphArtifacts, String> {
    Ok(PipelineGraphArtifacts {
        registry: read_json_artifact("pipeline graph registry", registry_path)?,
    })
}

fn read_json_artifact(label: &str, path: &Path) -> Result<JsonValue, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {label} artifact {}: {err}", path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|err| format!("invalid {label} artifact {}: {err}", path.display()))
}

/// An artifact's path: the environment's when it names one, else the build tree's (the runtime
/// image names its own copies by environment variable).
pub fn artifact_path_from(raw: Option<&str>, default_relative_path: &str) -> PathBuf {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(
            || repository_root().join(default_relative_path),
            PathBuf::from,
        )
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .components()
        .collect()
}

#[derive(Debug)]
pub struct PipelineGraphError {
    message: String,
}

#[derive(Serialize)]
struct PipelineGraphErrorResponse<'a> {
    code: &'a str,
    message: &'a str,
}

impl IntoResponse for PipelineGraphError {
    fn into_response(self) -> Response {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(PipelineGraphErrorResponse {
                code: "pipeline_graph_registry_invalid",
                message: &self.message,
            }),
        )
            .into_response()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::{
        artifact_path_from, load_pipeline_graph_artifacts_from_path, pipeline_graph_artifacts,
    };
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn registry_is_the_foundation_platform_pipeline_graph_contract() {
        let graph = &pipeline_graph_artifacts()
            .expect("pipeline graph artifacts")
            .registry;

        assert_eq!(graph["schema_version"], 2);
        assert_eq!(graph["owner"], "foundation-platform");
        assert_eq!(
            graph["viewer_policy"]["canonical_store"],
            "foundation-platform"
        );
        assert_eq!(graph["viewer_policy"]["ui_state_store"], "product-viewer");
        assert!(graph["nodes"].as_array().expect("nodes array").len() >= 32);
        assert!(graph["edges"].as_array().expect("edges array").len() >= 30);
    }

    #[test]
    fn v1_outbox_fanout_ids_use_final_contract_names() {
        let registry = &pipeline_graph_artifacts()
            .expect("pipeline graph artifacts")
            .registry;
        let example: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../docs/catalog/pipeline-graph.v1.example.json"
        ))
        .expect("pipeline graph example");

        for graph in [registry, &example] {
            let nodes = graph["nodes"].as_array().expect("nodes array");
            let stable_nodes = nodes
                .iter()
                .filter(|node| node["id"] == "outbox-catalog-event-fanout")
                .collect::<Vec<_>>();
            assert_eq!(stable_nodes.len(), 1);
            assert_eq!(stable_nodes[0]["type"], "serving_surface");
            assert_eq!(stable_nodes[0]["surface_kind"], "outbox_event");
            assert_eq!(
                stable_nodes[0]["runtime_bindings"],
                json!([{"kind": "outbox_scope", "value": "catalog"}])
            );
            assert!(!nodes
                .iter()
                .any(|node| node["id"] == "outbox-catalog-fanout"));

            let edges = graph["edges"].as_array().expect("edges array");
            for (stable_id, from, to) in [
                (
                    "industrial-complex-gold-pointer-publish-to-outbox-catalog-event-fanout",
                    "industrial-complex-gold-pointer-publish",
                    "outbox-catalog-event-fanout",
                ),
                (
                    "outbox-catalog-event-fanout-to-event-fabric-registry",
                    "outbox-catalog-event-fanout",
                    "event-fabric-registry",
                ),
                (
                    "outbox-catalog-event-fanout-to-gongzzang-catalog-consumer-receiver",
                    "outbox-catalog-event-fanout",
                    "gongzzang-catalog-consumer-receiver",
                ),
                (
                    "outbox-catalog-event-fanout-to-dawneer-catalog-consumer-receiver",
                    "outbox-catalog-event-fanout",
                    "dawneer-catalog-consumer-receiver",
                ),
            ] {
                let edge = edges
                    .iter()
                    .find(|edge| edge["id"] == stable_id)
                    .expect("stable v1 edge id");
                assert_eq!(edge["from"], from);
                assert_eq!(edge["to"], to);
            }
        }
    }

    #[test]
    fn artifact_path_uses_env_override_or_repo_default() {
        assert_eq!(
            artifact_path_from(
                Some(" target/custom/pipeline-graph.json "),
                "docs/catalog/pipeline-graph.v1.json",
            ),
            PathBuf::from("target/custom/pipeline-graph.json")
        );

        assert!(
            artifact_path_from(None, "docs/catalog/pipeline-graph.v1.json")
                .ends_with("docs/catalog/pipeline-graph.v1.json")
        );
    }

    #[test]
    fn pipeline_graph_artifacts_load_from_files() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!(
            "foundation-platform-pipeline-graph-artifacts-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root)?;
        let registry_path = root.join("registry.json");
        std::fs::write(
            &registry_path,
            serde_json::to_vec(&json!({
                "schema_version": 2,
                "generated_at_utc": "2026-05-19T00:00:00Z",
                "owner": "foundation-platform",
                "viewer_policy": {
                    "canonical_store": "foundation-platform",
                    "ui_state_store": "product-viewer"
                },
                "nodes": [
                    {
                        "id": "custom-cutover-blocker",
                        "type": "serving_surface",
                        "surface_kind": "quality_gate",
                        "status": "blocked",
                        "owner": "foundation-platform",
                        "title": "Custom blocker",
                        "description": "Loaded from artifact file",
                        "blocking_reason": "external proof required",
                        "target_state": "evidence attached",
                        "evidence_refs": [],
                        "runtime_bindings": []
                    }
                ],
                "edges": []
            }))?,
        )?;

        let artifacts =
            load_pipeline_graph_artifacts_from_path(&registry_path).expect("file-backed artifacts");
        let graph = artifacts.registry;

        assert_eq!(graph["schema_version"], 2);
        assert_eq!(graph["nodes"][0]["id"], "custom-cutover-blocker");

        let _ = std::fs::remove_dir_all(root);
        Ok(())
    }
}
