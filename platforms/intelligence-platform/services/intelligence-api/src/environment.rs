//! Every setting the Intelligence API reads from the environment, declared once as a clap argument the environment
//! gives (root ADR-0410 R1, W137b). The `*_from_lookup` builders are fed only through [`lookup`], so
//! this list is what the program needs; their tests inject maps instead.

/// The environment names the Intelligence API reads, each a clap argument of the same id and environment name.
pub const NAMES: &[&str] = &[
    "DATABASE_MAX_CONNECTIONS",
    "DATABASE_TIMEOUT_SECONDS",
    "DATABASE_URL",
    "FOUNDATION_PLATFORM_BASE_URL",
    "FOUNDATION_PLATFORM_INTELLIGENCE_WORKLOAD_IDENTITY_TOKEN_FILE",
    "FOUNDATION_PLATFORM_NORMALIZATION_PATH",
    "FOUNDATION_PLATFORM_TIMEOUT_SECONDS",
    "INTELLIGENCE_API_BIND",
    "INTELLIGENCE_CORS_ALLOWED_ORIGINS",
    "INTELLIGENCE_IDENTITY_BASE_URL",
    "INTELLIGENCE_INBOUND_AUTH_MODE",
    "INTELLIGENCE_INBOUND_SERVICE_ACTIONS",
    "INTELLIGENCE_INBOUND_SERVICE_PRODUCT_ID",
    "INTELLIGENCE_INBOUND_SERVICE_SUBJECT_ID",
    "INTELLIGENCE_INBOUND_SERVICE_TENANT_ID",
    "INTELLIGENCE_INBOUND_SERVICE_TOKEN",
    "INTELLIGENCE_MAX_BODY_BYTES",
    "INTELLIGENCE_MAX_CONCURRENCY",
    "INTELLIGENCE_RATE_LIMIT_BATCH_CONTROL_CAPACITY",
    "INTELLIGENCE_RATE_LIMIT_BATCH_CONTROL_COST",
    "INTELLIGENCE_RATE_LIMIT_BATCH_CONTROL_REFILL_PER_SECOND",
    "INTELLIGENCE_RATE_LIMIT_CHAT_CAPACITY",
    "INTELLIGENCE_RATE_LIMIT_CHAT_COST",
    "INTELLIGENCE_RATE_LIMIT_CHAT_REFILL_PER_SECOND",
    "INTELLIGENCE_RATE_LIMIT_DEFAULT_CAPACITY",
    "INTELLIGENCE_RATE_LIMIT_DEFAULT_COST",
    "INTELLIGENCE_RATE_LIMIT_DEFAULT_REFILL_PER_SECOND",
    "INTELLIGENCE_RATE_LIMIT_GRAPH_CONTEXT_CAPACITY",
    "INTELLIGENCE_RATE_LIMIT_GRAPH_CONTEXT_COST",
    "INTELLIGENCE_RATE_LIMIT_GRAPH_CONTEXT_REFILL_PER_SECOND",
    "INTELLIGENCE_RATE_LIMIT_MODE",
    "INTELLIGENCE_RATE_LIMIT_NORMALIZATION_SUBMIT_CAPACITY",
    "INTELLIGENCE_RATE_LIMIT_NORMALIZATION_SUBMIT_COST",
    "INTELLIGENCE_RATE_LIMIT_NORMALIZATION_SUBMIT_REFILL_PER_SECOND",
    "INTELLIGENCE_RATE_LIMIT_PREFIX",
    "INTELLIGENCE_RATE_LIMIT_REDIS_URL",
    "INTELLIGENCE_RATE_LIMIT_RETRIEVAL_CAPACITY",
    "INTELLIGENCE_RATE_LIMIT_RETRIEVAL_COST",
    "INTELLIGENCE_RATE_LIMIT_RETRIEVAL_REFILL_PER_SECOND",
    "INTELLIGENCE_RATE_LIMIT_TIMEOUT_MS",
    "INTELLIGENCE_RATE_LIMIT_TTL_SECONDS",
    "INTELLIGENCE_REQUEST_TIMEOUT_SECONDS",
    "MODEL_GATEWAY_API_KEY",
    "MODEL_GATEWAY_BASE_URL",
    "MODEL_GATEWAY_CHAT_PATH",
    "MODEL_GATEWAY_DEFAULT_MODEL",
    "MODEL_GATEWAY_PROFILE_ID",
    "MODEL_GATEWAY_REASONING_EFFORT",
    "MODEL_GATEWAY_TIMEOUT_SECONDS",
    "MODEL_RUNTIME_API_KEY",
    "MODEL_RUNTIME_BASE_URL",
    "MODEL_RUNTIME_CHAT_PATH",
    "MODEL_RUNTIME_DEFAULT_MODEL",
    "MODEL_RUNTIME_PROFILE_ID",
    "MODEL_RUNTIME_REASONING_EFFORT",
    "MODEL_RUNTIME_TIMEOUT_SECONDS",
];

/// The value of the declared setting `name`, when the environment holds it.
///
/// A name not in [`NAMES`] is a programming error: a debug build stops on it, a release build reads
/// nothing.
#[must_use]
pub fn lookup(name: &str) -> Option<String> {
    debug_assert!(NAMES.contains(&name), "undeclared setting {name}");
    let command = clap::Command::new("intelligence-api")
        .no_binary_name(true)
        .args(NAMES.iter().map(|declared| {
            clap::Arg::new(*declared)
                .long(*declared)
                .env(*declared)
                .action(clap::ArgAction::Set)
                .hide_env_values(true)
        }));
    command
        .try_get_matches_from(std::iter::empty::<String>())
        .ok()?
        .try_get_one::<String>(name)
        .ok()
        .flatten()
        .cloned()
}
