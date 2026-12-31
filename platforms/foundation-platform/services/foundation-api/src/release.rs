//! What the release ships beside this server: the pipeline graph and the job list. Read once, at the start.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use foundation_contracts::data_catalog::AwsLane;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Value;

/// Both, as this server answers them.
pub struct Release {
    /// `docs/catalog/pipeline-graph.v1.json`.
    pub graph: Value,
    /// The AWS lanes of `orchestration/jobs.v1.json`.
    pub lanes: Vec<AwsLane>,
}

/// The part of the job list this reads.
#[derive(Deserialize)]
struct JobList {
    aws_jobs: Vec<Lane>,
}

#[derive(Deserialize)]
struct Lane {
    id: String,
    description: String,
    #[serde(default)]
    pipeline_graph_edges: Vec<String>,
}

impl Release {
    /// Both files, each at the path given or in the build tree: the runtime image names its own copies.
    ///
    /// # Errors
    /// One of them cannot be read or does not parse.
    pub fn read(graph: Option<&str>, jobs: Option<&str>) -> anyhow::Result<Self> {
        let jobs: JobList = file(jobs, "orchestration/jobs.v1.json")?;
        Ok(Self {
            graph: file(graph, "docs/catalog/pipeline-graph.v1.json")?,
            lanes: jobs
                .aws_jobs
                .into_iter()
                .map(|lane| AwsLane {
                    lane_id: lane.id,
                    description: lane.description,
                    pipeline_graph_edges: lane.pipeline_graph_edges,
                })
                .collect(),
        })
    }
}

fn file<T: DeserializeOwned>(given: Option<&str>, in_tree: &str) -> anyhow::Result<T> {
    let path = given.map_or_else(
        || {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(in_tree)
        },
        PathBuf::from,
    );
    let raw = std::fs::read(&path).with_context(|| format!("{} cannot be read", path.display()))?;
    serde_json::from_slice(&raw).with_context(|| format!("{} does not parse", path.display()))
}

#[cfg(test)]
mod tests {
    use super::Release;

    #[test]
    fn the_released_files_read_and_name_each_lane_once() -> anyhow::Result<()> {
        let Release { graph, lanes } = Release::read(None, None)?;
        assert_eq!(graph["schema_version"], 2);
        assert_eq!(graph["owner"], "foundation-platform");
        assert!(graph["nodes"]
            .as_array()
            .is_some_and(|nodes| nodes.len() >= 32));
        assert!(graph["edges"]
            .as_array()
            .is_some_and(|edges| edges.len() >= 30));
        let mut ids: Vec<&str> = lanes.iter().map(|lane| lane.lane_id.as_str()).collect();
        assert!(!ids.is_empty(), "the job list declares no AWS lane");
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), lanes.len(), "a lane is declared twice");
        Ok(())
    }

    #[test]
    fn a_file_that_is_not_there_stops_the_start() {
        assert!(Release::read(Some("no-such-graph.json"), None).is_err());
    }
}
