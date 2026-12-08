//! 비계 코퍼스를 색인하는 개발용 CLI.
//!
//! 이 바이너리는 `tenant:scaffold`에만 쓴다. 테넌트를 입력으로 받지 않으므로 정본
//! 범위로는 아예 쓸 수 없다 — 비계 자료가 정본으로 새는 것을 구조적으로 막는 자리다.

use clap::Parser;
use knowledge_application::{IndexCorpus, ReleaseRef, TenantScope, SCAFFOLD_TENANT_ID};
use knowledge_infrastructure::{
    LocalMarkdownSource, PostgresKnowledgeIndex, PostgresKnowledgeIndexConfig,
};

/// 색인할 비계 코퍼스: 각 값은 환경이 주는 clap 인자다(root ADR-0410 R1).
#[derive(Parser)]
struct Settings {
    /// 마크다운 코퍼스의 뿌리.
    #[arg(long = "root", env = "KNOWLEDGE_SCAFFOLD_ROOT")]
    root: String,
    /// 제품 id.
    #[arg(
        long = "product-id",
        env = "KNOWLEDGE_SCAFFOLD_PRODUCT_ID",
        default_value = "monorepo-docs"
    )]
    product_id: String,
    /// 릴리스 id: 명시해야 한다.
    #[arg(long = "release-id", env = "KNOWLEDGE_SCAFFOLD_RELEASE_ID")]
    release_id: String,
    /// 색인 저장소의 Postgres.
    #[arg(long = "database-url", env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();

    let Settings {
        root,
        product_id,
        release_id,
        database_url,
    } = Settings::parse();

    let scope = TenantScope::new(SCAFFOLD_TENANT_ID, product_id);
    let release = ReleaseRef::new(scope, release_id);

    let reader = LocalMarkdownSource::new(&root)?;
    let index =
        PostgresKnowledgeIndex::connect(PostgresKnowledgeIndexConfig::new(database_url, 10)?)
            .await?;

    let report = IndexCorpus {
        reader: &reader,
        index: &index,
    }
    .execute(&release)
    .await?;

    println!(
        "문서 {}개 읽음 → 조각 {}개 색인 → release {} 활성",
        report.documents, report.chunks, release.release_id
    );
    Ok(())
}
