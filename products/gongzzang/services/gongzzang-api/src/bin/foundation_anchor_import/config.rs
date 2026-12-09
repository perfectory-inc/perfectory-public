use chrono::{DateTime, Utc};
use clap::Parser;

use super::error::AnchorImporterError;
use super::util::parse_rfc3339_utc;
use super::{
    ANCHOR_SNAPSHOT_ID_ENV, BATCH_LIMIT_ENV, DATABASE_URL_ENV, DEFAULT_BATCH_LIMIT, EVENT_ID_ENV,
    MANIFEST_PATH_ENV, MAX_BATCH_LIMIT, OBJECT_PATHS_ENV, PUBLISHED_AT_ENV,
    SOURCE_GEOMETRY_VERSION_ENV,
};

/// Every setting the importer reads, each a clap argument the environment gives (root ADR-0410
/// R1, W137b). All optional here: [`ImporterConfig::from_env`] decides what a missing one means.
#[derive(Debug, Parser)]
#[command(name = "foundation-anchor-import", no_binary_name = true)]
struct Settings {
    #[arg(long, env = DATABASE_URL_ENV, hide_env_values = true)]
    database_url: Option<String>,
    #[arg(long, env = MANIFEST_PATH_ENV)]
    manifest_path: Option<String>,
    #[arg(long, env = OBJECT_PATHS_ENV)]
    object_paths: Option<String>,
    #[arg(long, env = ANCHOR_SNAPSHOT_ID_ENV)]
    anchor_snapshot_id: Option<String>,
    #[arg(long, env = SOURCE_GEOMETRY_VERSION_ENV)]
    source_geometry_version: Option<String>,
    #[arg(long, env = PUBLISHED_AT_ENV)]
    published_at: Option<String>,
    #[arg(long, env = EVENT_ID_ENV)]
    event_id: Option<String>,
    #[arg(long, env = BATCH_LIMIT_ENV)]
    batch_limit: Option<String>,
}

pub struct ImporterConfig {
    pub source: ImportSource,
    pub event_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSource {
    Local {
        manifest_path: String,
        object_paths: Vec<String>,
        anchor_snapshot_id: String,
        source_geometry_version: String,
        foundation_platform_updated_at: DateTime<Utc>,
    },
    EventPayload,
    PendingInboxBatch {
        batch_limit: i64,
    },
}

impl ImporterConfig {
    /// The database URL and the import the environment asks for.
    pub(super) fn from_env() -> Result<(String, Self), AnchorImporterError> {
        let settings = Settings::parse_from(std::iter::empty::<String>());
        let database_url = given(settings.database_url).ok_or(AnchorImporterError::MissingEnv {
            name: DATABASE_URL_ENV,
        })?;
        let event_id = given(settings.event_id);
        let source = import_source_from_env_values(ImportSourceEnvValues {
            manifest_path: given(settings.manifest_path),
            object_paths: given(settings.object_paths),
            anchor_snapshot_id: given(settings.anchor_snapshot_id),
            source_geometry_version: given(settings.source_geometry_version),
            published_at: given(settings.published_at),
            event_id: event_id.clone(),
            batch_limit: given(settings.batch_limit),
        })?;

        Ok((database_url, Self { source, event_id }))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportSourceEnvValues {
    pub manifest_path: Option<String>,
    pub object_paths: Option<String>,
    pub anchor_snapshot_id: Option<String>,
    pub source_geometry_version: Option<String>,
    pub published_at: Option<String>,
    pub event_id: Option<String>,
    pub batch_limit: Option<String>,
}

pub fn import_source_from_env_values(
    values: ImportSourceEnvValues,
) -> Result<ImportSource, AnchorImporterError> {
    let local_mode = values.manifest_path.is_some()
        || values.object_paths.is_some()
        || values.anchor_snapshot_id.is_some()
        || values.source_geometry_version.is_some()
        || values.published_at.is_some();
    if local_mode {
        return Ok(ImportSource::Local {
            manifest_path: required_config_value(values.manifest_path, MANIFEST_PATH_ENV)?,
            object_paths: object_paths_from_value(&required_config_value(
                values.object_paths,
                OBJECT_PATHS_ENV,
            )?)?,
            anchor_snapshot_id: required_config_value(
                values.anchor_snapshot_id,
                ANCHOR_SNAPSHOT_ID_ENV,
            )?,
            source_geometry_version: required_config_value(
                values.source_geometry_version,
                SOURCE_GEOMETRY_VERSION_ENV,
            )?,
            foundation_platform_updated_at: parse_rfc3339_utc(&required_config_value(
                values.published_at,
                PUBLISHED_AT_ENV,
            )?)?,
        });
    }

    if values.event_id.is_some() {
        return Ok(ImportSource::EventPayload);
    }

    Ok(ImportSource::PendingInboxBatch {
        batch_limit: parse_batch_limit(values.batch_limit.as_deref())?,
    })
}

fn required_config_value(
    value: Option<String>,
    name: &'static str,
) -> Result<String, AnchorImporterError> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .ok_or(AnchorImporterError::MissingEnv { name })
}

fn parse_batch_limit(value: Option<&str>) -> Result<i64, AnchorImporterError> {
    let Some(value) = value else {
        return Ok(DEFAULT_BATCH_LIMIT);
    };
    let parsed = value
        .trim()
        .parse::<i64>()
        .map_err(|_| AnchorImporterError::InvalidBatchLimit)?;
    if (1..=MAX_BATCH_LIMIT).contains(&parsed) {
        return Ok(parsed);
    }

    Err(AnchorImporterError::InvalidBatchLimit)
}

/// A setting's value trimmed, or `None` when it is missing or blank.
fn given(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn object_paths_from_value(value: &str) -> Result<Vec<String>, AnchorImporterError> {
    let paths = value
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
        .collect::<Vec<_>>();
    if paths.is_empty() {
        return Err(AnchorImporterError::MissingEnv {
            name: OBJECT_PATHS_ENV,
        });
    }
    Ok(paths)
}
