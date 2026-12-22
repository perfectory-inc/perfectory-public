//! What the API and the workers both read from the environment, through the caller's `lookup` (each
//! program declares its own names).

use std::fmt::Display;
use std::str::FromStr;
use std::sync::Arc;

use intelligence_normalization_application::{
    FoundationSubmissionError, ModelGateway, ModelReasoningEffort, NormalizationProposalGenerator,
};

use crate::{
    FoundationPlatformNormalizationConfig, ModelBackedNormalizationProposalGenerator,
    NormalizationGeneratorConfig, OllamaNativeModelGateway, OllamaNativeModelGatewayConfig,
    OpenAiCompatibleModelGateway, OpenAiCompatibleModelGatewayConfig, WorkloadTokenProvider,
};

/// The setting `key`, or `default` when it is not set.
///
/// # Errors
/// A value that does not parse, or zero.
pub fn positive_from_lookup<T>(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &str,
    default: T,
) -> Result<T, String>
where
    T: FromStr<Err: Display> + Default + PartialEq,
{
    let Some(raw) = lookup(key) else {
        return Ok(default);
    };
    let value: T = raw
        .trim()
        .parse()
        .map_err(|error| format!("{key} is invalid: {error}"))?;
    if value == T::default() {
        return Err(format!("{key} must be greater than zero"));
    }
    Ok(value)
}

/// Resolves when the process is asked to stop: SIGTERM or Ctrl-C.
///
/// # Panics
/// When the signal handler does not install: a process that cannot hear a stop must not run.
#[allow(clippy::expect_used)]
pub async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

/// The Foundation Platform the submissions go to; `None` when the environment names none.
///
/// # Errors
/// A base URL without a workload token file, or a token file that does not read.
pub fn foundation_platform_config_from_lookup(
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<Option<FoundationPlatformNormalizationConfig>, FoundationSubmissionError> {
    let Some(base_url) = lookup("FOUNDATION_PLATFORM_BASE_URL") else {
        return Ok(None);
    };

    let submission_path = lookup("FOUNDATION_PLATFORM_NORMALIZATION_PATH")
        .unwrap_or_else(|| "/internal/normalization/proposals".to_string());
    let workload_token_provider = workload_token_provider_from_lookup(&lookup)?;
    if workload_token_provider.is_none() {
        return Err(FoundationSubmissionError::InvalidResponse {
            message: "FOUNDATION_PLATFORM_INTELLIGENCE_WORKLOAD_IDENTITY_TOKEN_FILE is required when the Foundation Platform base URL is set".to_string(),
        });
    }
    let timeout_seconds = lookup("FOUNDATION_PLATFORM_TIMEOUT_SECONDS")
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);

    Ok(Some(FoundationPlatformNormalizationConfig {
        base_url,
        submission_path,
        workload_token_provider,
        timeout_seconds,
    }))
}

fn workload_token_provider_from_lookup(
    lookup: &impl Fn(&str) -> Option<String>,
) -> Result<Option<WorkloadTokenProvider>, FoundationSubmissionError> {
    if let Some(token_file) =
        lookup("FOUNDATION_PLATFORM_INTELLIGENCE_WORKLOAD_IDENTITY_TOKEN_FILE")
            .filter(|value| !value.trim().is_empty())
    {
        return WorkloadTokenProvider::from_file(token_file.trim()).map(Some);
    }
    Ok(None)
}

/// The model runtime a program talks to, built from [`model_runtime_config_from_lookup`].
pub struct ModelRuntime {
    pub gateway: Arc<dyn ModelGateway>,
    pub generator: Arc<dyn NormalizationProposalGenerator>,
    pub default_model: String,
}

/// The model gateway and the proposal generator on it; `None` when the environment names no runtime.
///
/// # Errors
/// As [`model_runtime_config_from_lookup`], or a gateway that refuses its settings.
pub fn model_runtime_from_lookup(
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<Option<ModelRuntime>, FoundationSubmissionError> {
    let Some(config) = model_runtime_config_from_lookup(lookup)? else {
        return Ok(None);
    };
    let refused = |message: String| FoundationSubmissionError::InvalidResponse { message };
    let default_model = config.default_model.clone();
    let gateway: Arc<dyn ModelGateway> = if config.chat_path.trim() == "/api/chat" {
        Arc::new(
            OllamaNativeModelGateway::new(OllamaNativeModelGatewayConfig {
                base_url: config.base_url,
                chat_path: config.chat_path,
                api_key: config.api_key,
                default_model: config.default_model,
                timeout_seconds: config.timeout_seconds,
            })
            .map_err(|error| refused(error.to_string()))?,
        )
    } else {
        Arc::new(
            OpenAiCompatibleModelGateway::new(OpenAiCompatibleModelGatewayConfig {
                base_url: config.base_url,
                chat_path: config.chat_path,
                api_key: config.api_key,
                default_model: config.default_model,
                timeout_seconds: config.timeout_seconds,
            })
            .map_err(|error| refused(error.to_string()))?,
        )
    };
    let generator = Arc::new(ModelBackedNormalizationProposalGenerator::new_dyn(
        gateway.clone(),
        NormalizationGeneratorConfig {
            profile_id: config.profile_id,
            model_id: Some(default_model.clone()),
            prompt_id: "normalization-proposal-v1".to_string(),
            prompt_version: "v1".to_string(),
            temperature: 0.1,
            max_output_tokens: 1024,
            reasoning_effort: config.reasoning_effort,
        },
    ));
    Ok(Some(ModelRuntime {
        gateway,
        generator,
        default_model,
    }))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelRuntimeEnvConfig {
    pub base_url: String,
    pub chat_path: String,
    pub api_key: Option<String>,
    pub default_model: String,
    pub profile_id: String,
    pub timeout_seconds: u64,
    pub reasoning_effort: Option<ModelReasoningEffort>,
}

/// The model runtime the environment names; `None` when it names no base URL.
///
/// # Errors
/// A base URL without a default model, or an unknown reasoning effort.
pub fn model_runtime_config_from_lookup(
    lookup: impl Fn(&str) -> Option<String>,
) -> Result<Option<ModelRuntimeEnvConfig>, FoundationSubmissionError> {
    let Some(base_url) = env_value(&lookup, "MODEL_RUNTIME_BASE_URL", "MODEL_GATEWAY_BASE_URL")
    else {
        return Ok(None);
    };
    let Some(default_model) = env_value(
        &lookup,
        "MODEL_RUNTIME_DEFAULT_MODEL",
        "MODEL_GATEWAY_DEFAULT_MODEL",
    ) else {
        return Err(FoundationSubmissionError::InvalidResponse {
            message: "MODEL_RUNTIME_DEFAULT_MODEL is required when MODEL_RUNTIME_BASE_URL is set"
                .to_string(),
        });
    };
    let chat_path = env_value(
        &lookup,
        "MODEL_RUNTIME_CHAT_PATH",
        "MODEL_GATEWAY_CHAT_PATH",
    )
    .unwrap_or_else(|| "/v1/chat/completions".to_string());
    let api_key = env_value(&lookup, "MODEL_RUNTIME_API_KEY", "MODEL_GATEWAY_API_KEY")
        .filter(|value| !value.is_empty());
    let timeout_seconds = env_value(
        &lookup,
        "MODEL_RUNTIME_TIMEOUT_SECONDS",
        "MODEL_GATEWAY_TIMEOUT_SECONDS",
    )
    .and_then(|value| value.parse().ok())
    .unwrap_or(30);
    let profile_id = env_value(
        &lookup,
        "MODEL_RUNTIME_PROFILE_ID",
        "MODEL_GATEWAY_PROFILE_ID",
    )
    .unwrap_or_else(|| "normalization-default".to_string());
    let reasoning_effort = env_value(
        &lookup,
        "MODEL_RUNTIME_REASONING_EFFORT",
        "MODEL_GATEWAY_REASONING_EFFORT",
    )
    .map(|value| parse_reasoning_effort(&value))
    .transpose()?;

    Ok(Some(ModelRuntimeEnvConfig {
        base_url,
        chat_path,
        api_key,
        default_model,
        profile_id,
        timeout_seconds,
        reasoning_effort,
    }))
}

fn parse_reasoning_effort(value: &str) -> Result<ModelReasoningEffort, FoundationSubmissionError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" => Ok(ModelReasoningEffort::None),
        "low" => Ok(ModelReasoningEffort::Low),
        "medium" => Ok(ModelReasoningEffort::Medium),
        "high" => Ok(ModelReasoningEffort::High),
        _ => Err(FoundationSubmissionError::InvalidResponse {
            message: "MODEL_RUNTIME_REASONING_EFFORT must be one of none, low, medium, high"
                .to_string(),
        }),
    }
}

fn env_value(
    lookup: &impl Fn(&str) -> Option<String>,
    primary_key: &str,
    fallback_key: &str,
) -> Option<String> {
    lookup(primary_key).or_else(|| lookup(fallback_key))
}
