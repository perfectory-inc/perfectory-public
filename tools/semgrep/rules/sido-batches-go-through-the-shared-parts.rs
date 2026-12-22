// Fixture for tools/semgrep/rules/sido-batches-go-through-the-shared-parts.yml (`opengrep scan --test`). Not built.

fn sidos(connection: &Connection) {
    // ruleid: sido-batches-go-through-the-shared-parts
    connection.prepare("SELECT DISTINCT substr(pnu, 1, 2) FROM placed ORDER BY 1")?;
    // ruleid: sido-batches-go-through-the-shared-parts
    connection.prepare("select distinct left(serving_pnu, 2) from placed")?;
    // ok: sido-batches-go-through-the-shared-parts
    connection.prepare("SELECT substr(pnu, 1, 2) AS sido, count(*) FROM served GROUP BY 1")?;
    // ok: sido-batches-go-through-the-shared-parts
    let targets = spool_by_sido(connection, query, dir)?;
}
