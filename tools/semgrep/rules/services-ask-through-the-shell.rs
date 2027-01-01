// Fixture for tools/semgrep/rules/services-ask-through-the-shell.yml (`opengrep scan --test`). Not compiled.

fn beside_the_shell() -> reqwest::Result<reqwest::Client> {
    // ruleid: services-ask-through-the-shell
    reqwest::Client::builder().timeout(WITHIN).build()
}

fn any_host() -> reqwest::Client {
    // ruleid: services-ask-through-the-shell
    reqwest::Client::new()
}

// The accepted form.
fn through_the_shell() -> anyhow::Result<reqwest::Client> {
    // ok: services-ask-through-the-shell
    Ok(service_shell::outward(crate::SERVICE)?.timeout(WITHIN).build()?)
}

async fn beside_the_row(tx: Transaction<'_, Postgres>) -> sqlx::Result<()> {
    // ruleid: services-commit-through-the-shell
    tx.commit().await
}

// The accepted form.
async fn with_the_row(tx: Transaction<'_, Postgres>) -> sqlx::Result<()> {
    // ok: services-commit-through-the-shell
    service_shell::commit(tx).await
}

async fn in_its_own_loop(pool: PgPool) {
    // ruleid: services-go-round-through-the-shell
    let mut every = tokio::time::interval(EVERY);
}

// The accepted form.
async fn as_a_round(pool: PgPool) {
    // ok: services-go-round-through-the-shell
    LOOKS.run(pool.clone(), || look(&pool)).await;
}

async fn beside_the_table(tx: &mut PgConnection) -> sqlx::Result<()> {
    // ruleid: members-are-told-in-one-place
    sqlx::query("INSERT INTO member.notification (kind) VALUES ($1)").execute(tx).await
}

// The accepted form.
async fn from_the_table(tx: &mut PgConnection) -> sqlx::Result<()> {
    // ok: members-are-told-in-one-place
    News::ListingApproved.tell(tx, member_id, listing_id, None).await
}
