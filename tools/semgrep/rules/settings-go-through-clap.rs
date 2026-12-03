// Fixture for tools/semgrep/rules/settings-go-through-clap.yml (`opengrep scan --test`). Not compiled.

use foundation_shared_kernel::settings::{self, non_blank};

#[derive(clap::Args)]
struct Bucket {
    // ok: settings-go-through-clap
    #[arg(long = "r2-lakehouse-bucket", env = "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET", value_parser = non_blank)]
    bucket: String,
}

fn loads() -> Result<Bucket, clap::Error> {
    // ok: settings-go-through-clap
    settings::from_env::<Bucket>()
}

fn by_hand() -> Option<String> {
    // ruleid: settings-go-through-clap
    std::env::var("FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET").ok()
}

fn by_hand_os() -> bool {
    // ruleid: settings-go-through-clap
    env::var_os("FOUNDATION_PLATFORM_LAKEHOUSE_TABLES").is_some()
}

fn through_a_helper() -> anyhow::Result<String> {
    // ruleid: settings-go-through-clap
    required_env_value("FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET")
}
