//! 비계 색인을 질의하는 개발용 CLI.
//!
//! HTTP route를 만들지 않는 이유는 Intelligence ADR-0002가 승인 전 production RAG
//! endpoint를 금지하기 때문이다. route가 없으면 실수로 노출될 수 없다.

use clap::Parser;
use knowledge_application::{KnowledgeIndexPort, TenantScope, SCAFFOLD_TENANT_ID};
use knowledge_infrastructure::{PostgresKnowledgeIndex, PostgresKnowledgeIndexConfig};

/// `knowledge_scaffold_query <질의어>`.
#[derive(Parser)]
#[command(name = "knowledge_scaffold_query")]
struct Cli {
    /// 질의어.
    query: String,
    /// 질의할 제품.
    #[arg(
        long,
        env = "KNOWLEDGE_SCAFFOLD_PRODUCT_ID",
        default_value = "monorepo-docs"
    )]
    product_id: String,
    /// 색인 데이터베이스.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();

    let Cli {
        query,
        product_id,
        database_url,
    } = Cli::parse();

    let scope = TenantScope::new(SCAFFOLD_TENANT_ID, product_id);
    let index =
        PostgresKnowledgeIndex::connect(PostgresKnowledgeIndexConfig::new(database_url, 10)?)
            .await?;

    let hits = index.search(&scope, &query, 10).await?;
    if hits.is_empty() {
        println!("결과 없음: {query}");
        return Ok(());
    }
    for (rank, hit) in hits.iter().enumerate() {
        println!(
            "{}. {} [{}] #{}",
            rank + 1,
            hit.source_id,
            hit.headings.join(" > "),
            hit.chunk_ordinal
        );
    }
    Ok(())
}
