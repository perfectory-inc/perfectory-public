//! One-off, run again at will before launch (one-off: 옛 공짱 회원 이전 완료): the
//! old Gongzzang's member tables and its login server's, from the copies of its databases restored for this run alone
//! (`collect.lanes.gongzzang_member_import.restored_databases`, orchestration/foundation_dagster/restored_database.py),
//! whose addresses the run gives as `<env prefix>_SOURCE_DATABASE_URL` and `<env prefix>_LOGINS_DATABASE_URL`.
//!
//! This first part reads no row's value. The old service is not this repository's, so its schema is learnt
//! from the copy: the run reports the copy's databases, and each table's columns with their types and
//! the table's estimated rows (the catalog's own count, so no table is scanned on a volume the restore
//! loads lazily), the members' profile: counts by group the mapping is written from (`PROFILE`), and the logins':
//! how many hold each form of password hash and each social link (`LOGIN_PROFILE`), and how many members' logins are
//! theirs ([`matched`]). No hash, id or e-mail leaves the command.
//! Names and numbers are no person's values, and only they reach the run's log and metadata; the mapping into the member schema (config/gongzzang-member-import.contract.json) reads
//! rows once it names their columns.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};
use sqlx::PgConnection;

/// Where the run's restored copies answer.
const SOURCE: &str = "FOUNDATION_PLATFORM_GONGZZANG_MEMBER_IMPORT_SOURCE_DATABASE_URL";
const LOGINS: &str = "FOUNDATION_PLATFORM_GONGZZANG_MEMBER_IMPORT_LOGINS_DATABASE_URL";

/// Every column of every table outside PostgreSQL's own schemas, in order.
const COLUMNS: &str =
    "SELECT table_schema::text, table_name::text, column_name::text, data_type::text \
     FROM information_schema.columns \
     WHERE table_schema NOT IN ('pg_catalog', 'information_schema') \
     ORDER BY table_schema, table_name, ordinal_position";

/// Each table's estimated rows (`reltuples`, -1 for a table never analysed).
const ESTIMATES: &str = "SELECT n.nspname::text, c.relname::text, c.reltuples::bigint \
     FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
     WHERE c.relkind IN ('r', 'p') AND n.nspname NOT IN ('pg_catalog', 'information_schema')";

/// The counts the import's mapping is written from: groups and numbers only, never a row's value (a terms version's
/// type and code are the service's own words, not a person's).
const PROFILE: [(&str, &str); 6] = [
    (
        "terms",
        "SELECT t.type, t.terms_version_code AS code, t.is_required, t.status, t.effective_date::text AS effective, \
         count(a.id) AS agreements FROM gz_core.terms_version t \
         LEFT JOIN gz_core.user_terms_agreement a ON a.terms_version_id = t.id GROUP BY 1, 2, 3, 4, 5 ORDER BY 1, 5",
    ),
    (
        "agreed_by",
        "SELECT agreed_by_type, count(*) AS agreements FROM gz_core.user_terms_agreement GROUP BY 1 ORDER BY 1",
    ),
    (
        "users",
        "SELECT u.active, u.realm, u.pass_exempt, count(*) AS users, count(u.email_address) AS with_email, \
         count(v.user_id) AS verified, count(v.ci) AS with_ci, count(v.phone_number) AS with_phone, \
         count(v.verified_name) AS with_verified_name, count(NULLIF(btrim(coalesce(u.last_name, '') || \
         coalesce(u.first_name, '')), '')) AS with_name FROM gz_core.users u \
         LEFT JOIN gz_core.user_pass_verification v ON v.user_id = u.id GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
    ),
    (
        "verifications",
        "SELECT count(*) AS rows, count(DISTINCT user_id) AS users, count(DISTINCT ci) AS cis FROM gz_core.user_pass_verification",
    ),
    (
        "shared_emails",
        "SELECT count(*) AS emails FROM (SELECT lower(email_address) FROM gz_core.users \
         WHERE active AND email_address IS NOT NULL GROUP BY 1 HAVING count(*) > 1) shared",
    ),
    (
        "roles",
        "SELECT role, count(*) AS users FROM gz_core.user_role GROUP BY 1 ORDER BY 1",
    ),
];

/// The old login server's (Keycloak's) counts, over its members' realm but for `realms`. A hash is measured, never read:
/// its algorithm and cost are beside it (`credential_data`), and of the hash itself only the length is asked, which
/// Zitadel bounds.
const LOGIN_PROFILE: [(&str, &str); 4] = [
    (
        "realms",
        "SELECT r.name AS realm, e.enabled, e.email_verified, count(*) AS logins, count(e.email) AS with_email, \
         count(*) FILTER (WHERE lower(e.username) = lower(e.email)) AS named_by_email \
         FROM user_entity e JOIN realm r ON r.id = e.realm_id GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
    ),
    (
        "credentials",
        "SELECT c.type, count(*) AS credentials, count(DISTINCT c.user_id) AS logins FROM credential c \
         JOIN user_entity e ON e.id = c.user_id JOIN realm r ON r.id = e.realm_id \
         WHERE r.name = 'GongzzangPlatform' GROUP BY 1 ORDER BY 1",
    ),
    (
        "passwords",
        "SELECT c.credential_data::jsonb ->> 'algorithm' AS algorithm, \
         c.credential_data::jsonb ->> 'hashIterations' AS iterations, \
         c.credential_data::jsonb -> 'additionalParameters' AS parameters, \
         length(c.secret_data::jsonb ->> 'value') AS hash_characters, count(*) AS passwords FROM credential c \
         JOIN user_entity e ON e.id = c.user_id JOIN realm r ON r.id = e.realm_id \
         WHERE r.name = 'GongzzangPlatform' AND c.type = 'password' GROUP BY 1, 2, 3, 4 ORDER BY 1, 2, 3, 4",
    ),
    (
        "sign_ins",
        "SELECT password, providers, count(*) AS logins FROM ( \
             SELECT EXISTS (SELECT FROM credential c WHERE c.user_id = e.id AND c.type = 'password') AS password, \
                    ARRAY(SELECT DISTINCT f.identity_provider FROM federated_identity f WHERE f.user_id = e.id ORDER BY 1) \
                        AS providers \
             FROM user_entity e JOIN realm r ON r.id = e.realm_id WHERE r.name = 'GongzzangPlatform' AND e.enabled \
         ) s GROUP BY 1, 2 ORDER BY 1, 2",
    ),
];

/// A member's or a login's id and e-mail.
type Known = (String, Option<String>);

/// The active old members, and the logins that open.
const MEMBERS: &str =
    "SELECT id::text, lower(nullif(btrim(email_address), '')) FROM gz_core.users \
     WHERE active AND realm = 'GongzzangPlatform'";
const LOGIN_USERS: &str =
    "SELECT e.id::text, lower(nullif(btrim(e.email), '')) FROM user_entity e \
     JOIN realm r ON r.id = e.realm_id WHERE r.name = 'GongzzangPlatform' AND e.enabled";

/// How many members' logins are found: by the member's own id, with the same e-mail or another, or by the e-mail alone.
#[must_use]
pub fn matched(members: &[Known], logins: &[Known]) -> Value {
    let by_id: BTreeMap<&str, Option<&str>> = logins
        .iter()
        .map(|(id, email)| (id.as_str(), email.as_deref()))
        .collect();
    let emails: BTreeSet<&str> = logins
        .iter()
        .filter_map(|(_, email)| email.as_deref())
        .collect();
    let mut counts = BTreeMap::from([
        ("id_and_email", 0),
        ("id_alone", 0),
        ("email_alone", 0),
        ("none", 0),
    ]);
    for (id, email) in members {
        let how = match by_id.get(id.as_str()) {
            Some(theirs) if *theirs == email.as_deref() => "id_and_email",
            Some(_) => "id_alone",
            None if email.as_deref().is_some_and(|email| emails.contains(email)) => "email_alone",
            None => "none",
        };
        *counts.entry(how).or_default() += 1;
    }
    json!({ "members": members.len(), "logins": logins.len(), "found_by": counts })
}

/// The report of a copy: its databases and `schema.table` → its columns and estimated rows.
#[must_use]
pub fn report(
    databases: &[String],
    columns: &[(String, String, String, String)],
    estimates: &[(String, String, i64)],
) -> Value {
    let rows: BTreeMap<String, i64> = estimates
        .iter()
        .map(|(schema, table, rows)| (format!("{schema}.{table}"), *rows))
        .collect();
    let mut tables: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (schema, table, column, kind) in columns {
        tables
            .entry(format!("{schema}.{table}"))
            .or_default()
            .push(json!([column, kind]));
    }
    let tables: serde_json::Map<String, Value> = tables
        .into_iter()
        .map(|(name, columns)| {
            let estimated = rows.get(&name).copied();
            (
                name,
                json!({ "columns": columns, "estimated_rows": estimated }),
            )
        })
        .collect();
    json!({ "databases": databases, "tables": tables })
}

/// `url` naming `database` in place of its own: the restored copy's address is
/// `postgres://user:password@host:port/<database>?<options>`, its user and password percent-encoded.
fn within_database(url: &str, database: &str) -> String {
    let (address, options) = url
        .split_once('?')
        .map_or((url, None), |(a, o)| (a, Some(o)));
    let host = address.rsplit_once('/').map_or(address, |(host, _)| host);
    let name: String = database
        .bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' => {
                char::from(byte).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    options.map_or_else(
        || format!("{host}/{name}"),
        |options| format!("{host}/{name}?{options}"),
    )
}

/// What a copy holds: its report, and the counts `profile` asks of the database that holds `table`.
struct Read {
    report: Value,
    profile: serde_json::Map<String, Value>,
    known: Vec<Known>,
}

/// Each count of `profile`, asked in `schema`.
async fn count(
    conn: &mut PgConnection,
    schema: &str,
    profile: &[(&str, &str)],
) -> anyhow::Result<serde_json::Map<String, Value>> {
    sqlx::query("SELECT set_config('search_path', quote_ident($1), false)")
        .bind(schema)
        .execute(&mut *conn)
        .await?;
    let mut counts = serde_json::Map::new();
    for (name, query) in profile {
        let found: Option<Value> =
            sqlx::query_scalar(&format!("SELECT json_agg(p) FROM ({query}) p"))
                .fetch_one(&mut *conn)
                .await
                .with_context(|| format!("the profile {name} cannot be read"))?;
        counts.insert((*name).to_owned(), found.unwrap_or_else(|| json!([])));
    }
    Ok(counts)
}

/// Reads the copy at `source` ([`report`]) and, in the database and schema that hold `table`, each count of `profile`
/// and the ids and e-mails `known` selects.
async fn read(
    source: &str,
    table: &str,
    profile: &[(&str, &str)],
    known: &str,
) -> anyhow::Result<Read> {
    let pool = foundation_publisher_core::ledger_pool::connect(source)
        .await
        .context("a restored copy of the old Gongzzang's databases does not connect")?;
    let databases: Vec<String> = sqlx::query_scalar(
        "SELECT datname::text FROM pg_database WHERE NOT datistemplate ORDER BY 1",
    )
    .fetch_all(&pool)
    .await?;
    pool.close().await;
    // A catalog lists one database's tables: each database is read on its own connection, its
    // tables named `database.schema.table`. RDS's own database refuses every connection.
    let (mut columns, mut estimates) = (Vec::new(), Vec::new());
    let (mut counts, mut people) = (serde_json::Map::new(), Vec::new());
    for database in databases.iter().filter(|name| name.as_str() != "rdsadmin") {
        let pool =
            foundation_publisher_core::ledger_pool::connect(&within_database(source, database))
                .await
                .with_context(|| {
                    format!("the restored copy's database {database} does not connect")
                })?;
        let mut conn = pool.acquire().await?;
        let within = |schema: String| format!("{database}.{schema}");
        let found: Vec<(String, String, String, String)> =
            sqlx::query_as(COLUMNS).fetch_all(&mut *conn).await?;
        let holds = found
            .iter()
            .find(|(_, name, _, _)| name == table)
            .map(|(schema, _, _, _)| schema.clone());
        columns.extend(found.into_iter().map(|(s, t, c, k)| (within(s), t, c, k)));
        let found: Vec<(String, String, i64)> =
            sqlx::query_as(ESTIMATES).fetch_all(&mut *conn).await?;
        estimates.extend(found.into_iter().map(|(s, t, r)| (within(s), t, r)));
        if let Some(schema) = holds {
            counts = count(&mut conn, &schema, profile).await?;
            people = sqlx::query_as(known).fetch_all(&mut *conn).await?;
        }
        drop(conn);
        pool.close().await;
    }
    ensure!(
        !counts.is_empty(),
        "no database of the restored copy holds {table}"
    );
    Ok(Read {
        report: report(&databases, &columns, &estimates),
        profile: counts,
        known: people,
    })
}

/// Reports the restored copies' schemas and counts.
///
/// # Errors
/// A copy's address is not given, it does not connect, or it cannot be read.
pub async fn run() -> anyhow::Result<()> {
    let members = read(
        &settings::required(SOURCE)?,
        "user_pass_verification",
        &PROFILE,
        MEMBERS,
    )
    .await?;
    let logins = read(
        &settings::required(LOGINS)?,
        "user_entity",
        &LOGIN_PROFILE,
        LOGIN_USERS,
    )
    .await?;
    let mut counts = logins.profile;
    counts.insert("members".to_owned(), matched(&members.known, &logins.known));
    // The run's metadata is read in the console alone: the counts go to the log too.
    tracing::info!(logins = %Value::Object(counts.clone()), "the old logins");
    let mut summary = members.report;
    summary["profile"] = Value::Object(members.profile);
    summary["logins"] = logins.report;
    summary["logins"]["profile"] = Value::Object(counts);
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use foundation_disposable_database::{run_in_disposable_database, TestResult};

    use super::{count, matched, report, Known, LOGIN_PROFILE, LOGIN_USERS};

    #[test]
    fn a_members_login_is_found_by_id_then_by_email() {
        let known = |id: &str, email: Option<&str>| (id.to_owned(), email.map(str::to_owned));
        let counts = matched(
            &[
                known("1", Some("one@example.com")),
                known("2", Some("two@example.com")),
                known("3", Some("three@example.com")),
                known("4", None),
            ],
            &[
                known("1", Some("one@example.com")),
                known("2", Some("other@example.com")),
                known("9", Some("three@example.com")),
            ],
        );
        assert_eq!(
            counts,
            json!({ "members": 4, "logins": 3,
                    "found_by": { "id_and_email": 1, "id_alone": 1, "email_alone": 1, "none": 1 } })
        );
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn the_old_logins_are_counted_by_kind_and_no_hash_is_said() -> TestResult {
        run_in_disposable_database("old_logins", |pool| async move {
            sqlx::raw_sql(
                r#"CREATE TABLE realm (id varchar(36), name varchar(255));
                CREATE TABLE user_entity (id varchar(36), realm_id varchar(255), username varchar(255),
                    email varchar(255), email_verified boolean, enabled boolean);
                CREATE TABLE credential (user_id varchar(36), type varchar(255), credential_data text, secret_data text);
                CREATE TABLE federated_identity (user_id varchar(36), identity_provider varchar(255));
                INSERT INTO realm VALUES ('m', 'GongzzangPlatform'), ('s', 'GongzzangAdmin');
                INSERT INTO user_entity VALUES
                    ('1', 'm', 'one@example.com', 'One@example.com', true, true),
                    ('2', 'm', 'two', NULL, false, true),
                    ('3', 's', 'staff', 'staff@example.com', true, true);
                INSERT INTO federated_identity VALUES ('2', 'kakao');
                INSERT INTO credential SELECT id, 'password',
                    '{"hashIterations":27500,"algorithm":"pbkdf2-sha256","additionalParameters":{}}',
                    '{"value":"synthetic-hash","salt":"synthetic-salt"}' FROM user_entity WHERE id <> '2';"#,
            )
            .execute(&pool)
            .await?;
            let mut conn = pool.acquire().await?;
            let counts = Value::Object(count(&mut conn, "public", &LOGIN_PROFILE).await?);
            assert_eq!(
                counts["passwords"],
                json!([{ "algorithm": "pbkdf2-sha256", "iterations": "27500", "parameters": {},
                         "hash_characters": 14, "passwords": 1 }])
            );
            assert_eq!(
                counts["sign_ins"],
                json!([{ "password": false, "providers": ["kakao"], "logins": 1 },
                       { "password": true, "providers": [], "logins": 1 }])
            );
            assert_eq!(counts["realms"].as_array().map(Vec::len), Some(3));
            assert!(!counts.to_string().contains("synthetic"), "no hash leaves the database");
            let known: Vec<Known> = sqlx::query_as(LOGIN_USERS).fetch_all(&mut *conn).await?;
            assert_eq!(known.len(), 2, "the staff's realm is not read");
            Ok(())
        })
        .await
    }

    #[test]
    fn a_report_holds_names_types_and_counts_by_table() {
        let column = |table: &str, name: &str, kind: &str| {
            (
                "public".to_owned(),
                table.to_owned(),
                name.to_owned(),
                kind.to_owned(),
            )
        };
        let report = report(
            &["synthetic".to_owned()],
            &[
                column("member", "id", "bigint"),
                column("member", "email", "text"),
                column("office", "id", "bigint"),
            ],
            &[("public".to_owned(), "member".to_owned(), 2)],
        );
        assert_eq!(
            report,
            json!({
                "databases": ["synthetic"],
                "tables": {
                    "public.member": { "columns": [["id", "bigint"], ["email", "text"]], "estimated_rows": 2 },
                    "public.office": { "columns": [["id", "bigint"]], "estimated_rows": null }
                }
            })
        );
    }

    #[test]
    fn a_database_is_named_in_place_of_the_address_s_own() {
        let url = "postgres://user:p%2Fw@db.example.com:5432/postgres?sslmode=require";
        assert_eq!(
            super::within_database(url, "gongzzang_db"),
            "postgres://user:p%2Fw@db.example.com:5432/gongzzang_db?sslmode=require"
        );
        assert_eq!(
            super::within_database("postgres://u:p@h:1/postgres", "a b"),
            "postgres://u:p@h:1/a%20b"
        );
    }
}
