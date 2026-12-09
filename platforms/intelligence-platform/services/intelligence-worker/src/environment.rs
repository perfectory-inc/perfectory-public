//! Every setting the Intelligence worker reads from the environment, declared once as a clap argument the environment
//! gives (root ADR-0410 R1, W137b). The `*_from_lookup` builders are fed only through [`lookup`], so
//! this list is what the program needs; their tests inject maps instead.

/// The environment names the Intelligence worker reads, each a clap argument of the same id and environment name.
pub const NAMES: &[&str] = &[
    "BUILDING_REGISTER_FLOOR_PROPOSAL_DRY_RUN",
    "BUILDING_REGISTER_FLOOR_PROPOSAL_INPUT_PATH",
    "BUILDING_REGISTER_UNIT_PROPOSAL_DRY_RUN",
    "BUILDING_REGISTER_UNIT_PROPOSAL_INPUT_PATH",
    "DATABASE_MAX_CONNECTIONS",
    "DATABASE_TIMEOUT_SECONDS",
    "DATABASE_URL",
    "FOUNDATION_PLATFORM_BASE_URL",
    "FOUNDATION_PLATFORM_INTELLIGENCE_WORKLOAD_IDENTITY_TOKEN_FILE",
    "FOUNDATION_PLATFORM_NORMALIZATION_PATH",
    "FOUNDATION_PLATFORM_TIMEOUT_SECONDS",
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
    "NORMALIZATION_HUMAN_USER_ID",
    "NORMALIZATION_MINIMUM_CONFIDENCE",
    "NORMALIZATION_OUTBOX_DRAIN_BATCH_SIZE",
    "NORMALIZATION_OUTBOX_DRAIN_IDLE_SECONDS",
    "NORMALIZATION_OUTBOX_DRAIN_LEASE_SECONDS",
    "NORMALIZATION_OUTBOX_MAX_ATTEMPTS",
    "NORMALIZATION_PRODUCT_ID",
    "NORMALIZATION_TENANT_ID",
    "NORMALIZATION_TRACE_ID",
];

/// The value of the declared setting `name`, when the environment holds it.
///
/// A name not in [`NAMES`] is a programming error: a debug build stops on it, a release build reads
/// nothing.
#[must_use]
pub fn lookup(name: &str) -> Option<String> {
    debug_assert!(NAMES.contains(&name), "undeclared setting {name}");
    let command = clap::Command::new("intelligence-worker")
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
