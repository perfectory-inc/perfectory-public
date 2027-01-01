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
//! theirs and why a login is no member's ([`matched`]). No hash, id or e-mail leaves the command.
//! It reads the published listings too, and says by field name how the copy tells them otherwise than the old API. Those
//! for business members alone, which that API only counts, come from here (`gongzzang_listing_import::from_copy`): written
//! before the run hands the copies on ([`HANDS_ON`]), else rehearsed.
//! Names and numbers are no person's values, and only they reach the run's metadata (prod-check asset-checks); the mapping into the member schema (config/gongzzang-member-import.contract.json) reads
//! rows once it names their columns.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};
use sqlx::PgConnection;

use crate::gongzzang_listing_import;

/// Where the run's restored copies answer.
const SOURCE: &str = "FOUNDATION_PLATFORM_GONGZZANG_MEMBER_IMPORT_SOURCE_DATABASE_URL";
const LOGINS: &str = "FOUNDATION_PLATFORM_GONGZZANG_MEMBER_IMPORT_LOGINS_DATABASE_URL";
/// Set by the run that hands its copies on to the members' import after this command (`restored_database.py`).
const HANDS_ON: &str = "FOUNDATION_PLATFORM_GONGZZANG_MEMBER_IMPORT_HANDS_ON";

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
const PROFILE: [(&str, &str); 8] = [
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
    // Who cannot find a forgotten password by verifying their identity again: the import reads the newest
    // verification alone (foundation-member-api, src/import.rs), so it is the one asked here.
    (
        "without_ci",
        "SELECT count(*) AS members, count(*) FILTER (WHERE v.user_id IS NOT NULL) AS verified_once, \
         count(*) FILTER (WHERE nullif(btrim(v.phone_number), '') IS NOT NULL) AS with_phone, \
         count(*) FILTER (WHERE nullif(btrim(v.phone_number), '') IS NOT NULL AND coalesce(nullif(btrim(v.verified_name), ''), \
             nullif(btrim(coalesce(u.last_name, '') || coalesce(u.first_name, '')), '')) IS NOT NULL) AS with_name_and_phone \
         FROM gz_core.users u LEFT JOIN LATERAL (SELECT * FROM gz_core.user_pass_verification p \
             WHERE p.user_id = u.id ORDER BY p.version DESC LIMIT 1) v ON true \
         WHERE u.active AND u.realm = 'GongzzangPlatform' AND nullif(btrim(v.ci), '') IS NULL",
    ),
    // Beside the members' own count of who wrote them (`matched`): the authors who are no active member are the difference.
    (
        "published_listings",
        "SELECT count(*) AS listings, count(DISTINCT author_user_id) AS authors FROM gz_core.sale_property \
         WHERE active AND review_status::text = 'APPROVED'",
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

/// The old login server's (Keycloak's) counts, over its members' realm (contract
/// `logins.realm_name`) but for `realms`. A hash is measured, never read:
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
         WHERE r.name = 'gongzzang-platform' GROUP BY 1 ORDER BY 1",
    ),
    (
        "passwords",
        "SELECT c.credential_data::jsonb ->> 'algorithm' AS algorithm, \
         c.credential_data::jsonb ->> 'hashIterations' AS iterations, \
         c.credential_data::jsonb -> 'additionalParameters' AS parameters, \
         length(c.secret_data::jsonb ->> 'value') AS hash_characters, count(*) AS passwords FROM credential c \
         JOIN user_entity e ON e.id = c.user_id JOIN realm r ON r.id = e.realm_id \
         WHERE r.name = 'gongzzang-platform' AND c.type = 'password' GROUP BY 1, 2, 3, 4 ORDER BY 1, 2, 3, 4",
    ),
    (
        "sign_ins",
        "SELECT password, providers, count(*) AS logins FROM ( \
             SELECT EXISTS (SELECT FROM credential c WHERE c.user_id = e.id AND c.type = 'password') AS password, \
                    ARRAY(SELECT DISTINCT f.identity_provider FROM federated_identity f WHERE f.user_id = e.id ORDER BY 1) \
                        AS providers \
             FROM user_entity e JOIN realm r ON r.id = e.realm_id WHERE r.name = 'gongzzang-platform' AND e.enabled \
         ) s GROUP BY 1, 2 ORDER BY 1, 2",
    ),
];

/// A user of the old service.
#[derive(serde::Deserialize)]
pub struct Member {
    id: String,
    email: Option<String>,
    /// `active`, `left` or `staff`.
    standing: String,
    ci: bool,
    /// Whether they wrote a published listing.
    publishes: bool,
    /// When the old service last changed them (Unix milliseconds).
    changed: Option<i64>,
}

/// A login of the members' realm.
#[derive(serde::Deserialize)]
pub struct Login {
    id: String,
    email: Option<String>,
    /// `disabled`, `unconfirmed` (its e-mail), `action_pending` or `open`.
    state: String,
    /// Its password's algorithm and iterations.
    password: Option<String>,
    /// The services it is linked to.
    social: Option<String>,
    /// When it was made (Unix milliseconds).
    created: Option<i64>,
}

/// What is known of a login that is no active member's.
#[derive(PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
struct Stray<'a> {
    /// The standing of the user it is, `none` without one.
    user: &'a str,
    state: &'a str,
    password: Option<&'a str>,
    social: Option<&'a str>,
    /// Whether an active member has its e-mail: their second login.
    email_of_member: bool,
    /// Whether it was made after the last change the members' copy holds: that copy is the older one.
    after_copy: bool,
}

const MEMBERS: &str = "SELECT u.id::text, lower(nullif(btrim(u.email_address), '')) AS email, \
     CASE WHEN u.realm IS DISTINCT FROM 'GongzzangPlatform' THEN 'staff' WHEN u.active THEN 'active' ELSE 'left' END \
         AS standing, \
     coalesce((SELECT nullif(btrim(p.ci), '') IS NOT NULL FROM gz_core.user_pass_verification p \
               WHERE p.user_id = u.id ORDER BY p.version DESC LIMIT 1), false) AS ci, \
     EXISTS (SELECT FROM gz_core.sale_property s WHERE s.author_user_id = u.id AND s.active \
             AND s.review_status::text = 'APPROVED') AS publishes, \
     (extract(epoch FROM u.last_modified_at) * 1000)::bigint AS changed FROM gz_core.users u ORDER BY 1";
const LOGIN_USERS: &str = "SELECT e.id::text, lower(nullif(btrim(e.email), '')) AS email, \
     CASE WHEN NOT e.enabled THEN 'disabled' WHEN NOT e.email_verified THEN 'unconfirmed' \
          WHEN EXISTS (SELECT FROM user_required_action a WHERE a.user_id = e.id) THEN 'action_pending' \
          ELSE 'open' END AS state, \
     (SELECT concat_ws('/', c.credential_data::jsonb ->> 'algorithm', c.credential_data::jsonb ->> 'hashIterations') \
      FROM credential c WHERE c.user_id = e.id AND c.type = 'password' LIMIT 1) AS password, \
     (SELECT string_agg(f.identity_provider, '+' ORDER BY f.identity_provider) FROM federated_identity f \
      WHERE f.user_id = e.id) AS social, e.created_timestamp AS created \
     FROM user_entity e JOIN realm r ON r.id = e.realm_id WHERE r.name = 'gongzzang-platform' ORDER BY 1";

/// The copy's database that holds the old listings.
const LISTINGS_DATABASE: &str = "gongzzang_db";

/// How many active members' logins are found (by the member's own id, with the same e-mail or another, or closed; or by
/// the e-mail alone), and how many hold each set of ways in: a CI, and the password and social link of the open login
/// of their id, the one the import reads. Those who wrote a published listing are counted in each. Then the logins that
/// are no active member's, by what is known of them ([`Stray`]).
#[must_use]
pub fn matched(users: &[Member], logins: &[Login]) -> Value {
    let members: Vec<&Member> = users
        .iter()
        .filter(|user| user.standing == "active")
        .collect();
    let by_id: BTreeMap<&str, &Login> = logins
        .iter()
        .map(|login| (login.id.as_str(), login))
        .collect();
    let emails: BTreeSet<&str> = logins
        .iter()
        .filter_map(|login| login.email.as_deref())
        .collect();
    let mut counts = BTreeMap::from([
        ("id_and_email", 0),
        ("id_alone", 0),
        ("id_disabled", 0),
        ("email_alone", 0),
        ("none", 0),
    ]);
    let mut ways: BTreeMap<(bool, Option<&str>, Option<&str>), (u32, u32)> = BTreeMap::new();
    for member in &members {
        let login = by_id.get(member.id.as_str());
        let email = member.email.as_deref();
        let how = match login {
            Some(login) if login.state == "disabled" => "id_disabled",
            Some(login) if login.email.as_deref() == email => "id_and_email",
            Some(_) => "id_alone",
            None if email.is_some_and(|email| emails.contains(email)) => "email_alone",
            None => "none",
        };
        *counts.entry(how).or_default() += 1;
        let (password, social) = login
            .filter(|login| login.state != "disabled")
            .map_or((None, None), |login| {
                (login.password.as_deref(), login.social.as_deref())
            });
        let held = ways.entry((member.ci, password, social)).or_default();
        held.0 += 1;
        held.1 += u32::from(member.publishes);
    }
    let ways: Vec<Value> = ways
        .into_iter()
        .map(|((ci, password, social), (members, publishers))| {
            json!({ "ci": ci, "password": password, "social": social,
                    "members": members, "publishers": publishers })
        })
        .collect();
    json!({ "members": members.len(), "logins": logins.len(), "found_by": counts, "ways_in": ways,
            "without_member": strays(users, logins) })
}

/// The logins that are no active member's, counted by [`Stray`].
fn strays(users: &[Member], logins: &[Login]) -> Vec<Value> {
    let standings: BTreeMap<&str, &str> = users
        .iter()
        .map(|user| (user.id.as_str(), user.standing.as_str()))
        .collect();
    let emails: BTreeSet<&str> = users
        .iter()
        .filter(|user| user.standing == "active")
        .filter_map(|user| user.email.as_deref())
        .collect();
    let copied = users.iter().filter_map(|user| user.changed).max();
    let mut found: BTreeMap<Stray<'_>, u32> = BTreeMap::new();
    for login in logins {
        let user = standings.get(login.id.as_str()).copied().unwrap_or("none");
        if user == "active" {
            continue;
        }
        let stray = Stray {
            user,
            state: &login.state,
            password: login.password.as_deref(),
            social: login.social.as_deref(),
            email_of_member: login
                .email
                .as_deref()
                .is_some_and(|email| emails.contains(email)),
            after_copy: login.created > copied,
        };
        *found.entry(stray).or_default() += 1;
    }
    found
        .into_iter()
        .map(|(stray, count)| {
            let mut group = json!(stray);
            group["logins"] = json!(count);
            group
        })
        .collect()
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
    known: Value,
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
        let found: Option<Value> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT json_agg(p) FROM ({query}) p"
        )))
        .fetch_one(&mut *conn)
        .await
        .with_context(|| format!("the profile {name} cannot be read"))?;
        counts.insert((*name).to_owned(), found.unwrap_or_else(|| json!([])));
    }
    Ok(counts)
}

/// The rows `query` selects in `schema`, as one JSON array.
async fn rows(conn: &mut PgConnection, schema: &str, query: &str) -> anyhow::Result<Value> {
    let mut found = count(conn, schema, &[("known", query)]).await?;
    Ok(found["known"].take())
}

/// `rows` as what they are. serde's own error would name a value.
fn people<T: serde::de::DeserializeOwned>(rows: Value) -> anyhow::Result<Vec<T>> {
    serde_json::from_value(rows).map_err(|_| {
        anyhow::anyhow!("the old members, logins or listings are not read as they are asked")
    })
}

/// Reads the copy at `source` ([`report`]) and, in the database and schema that hold `table`, each count of `profile`
/// and the rows `known` selects.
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
    let (mut counts, mut people) = (serde_json::Map::new(), Value::Null);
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
            people = rows(&mut conn, &schema, known).await?;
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

/// Reports the restored copies' schemas and counts, and imports the listings the old API does not give.
///
/// # Errors
/// A copy's address is not given, it does not connect, or it cannot be read; or the listings are not imported.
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
    counts.insert(
        "members".to_owned(),
        matched(&people(members.known)?, &people(logins.known)?),
    );
    for name in ["without_ci", "published_listings"] {
        counts.insert(name.to_owned(), members.profile[name].clone());
    }
    let counts = Value::Object(counts);
    let listings = {
        let pool = foundation_publisher_core::ledger_pool::connect(&within_database(
            &settings::required(SOURCE)?,
            LISTINGS_DATABASE,
        ))
        .await
        .context("the restored copy's listings do not connect")?;
        let mut conn = pool.acquire().await?;
        people(rows(&mut conn, "gz_core", gongzzang_listing_import::COPIED).await?)?
    };
    let mut summary = members.report;
    let hands_on = settings::one_switch(HANDS_ON)?.unwrap_or(false);
    summary["listings"] = Box::pin(gongzzang_listing_import::from_copy(listings, hands_on)).await?;
    summary["profile"] = Value::Object(members.profile);
    summary["logins"] = logins.report;
    summary["logins"]["profile"] = counts;
    foundation_publisher_core::pipes::outcome("unchanged", Some(&summary));
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use foundation_disposable_database::{run_in_disposable_database, TestResult};

    use super::{
        count, gongzzang_listing_import, matched, people, report, rows, Login, Member,
        LOGIN_PROFILE, LOGIN_USERS, MEMBERS, PROFILE,
    };

    #[test]
    fn a_members_login_is_found_by_id_then_by_email_and_a_login_without_one_says_why(
    ) -> anyhow::Result<()> {
        let user = |id: &str, email: Option<&str>, standing: &str, ci: bool, publishes: bool| {
            json!({ "id": id, "email": email, "standing": standing, "ci": ci, "publishes": publishes,
                    "changed": 10 })
        };
        let login = |id: &str, email: &str, state: &str, password: Option<&str>, created: i64| {
            json!({ "id": id, "email": email, "state": state, "password": password,
                    "social": password.is_none().then_some("kakao"), "created": created })
        };
        let users: Vec<Member> = people(json!([
            user("1", Some("one@example.com"), "active", true, false),
            user("2", Some("two@example.com"), "active", false, true),
            user("3", Some("three@example.com"), "active", false, true),
            user("4", None, "active", false, false),
            user("5", Some("five@example.com"), "active", false, false),
            user("6", Some("six@example.com"), "left", false, false),
        ]))?;
        let logins: Vec<Login> = people(json!([
            login("1", "one@example.com", "open", Some("argon2/5"), 1),
            login("2", "other@example.com", "unconfirmed", None, 1),
            login("5", "five@example.com", "disabled", Some("argon2/5"), 1),
            login("6", "six@example.com", "open", None, 1),
            login("8", "eight@example.com", "unconfirmed", None, 11),
            login("9", "three@example.com", "open", None, 1),
        ]))?;
        let way = |ci: bool,
                   password: Option<&str>,
                   social: Option<&str>,
                   members: u32,
                   publishers: u32| {
            json!({ "ci": ci, "password": password, "social": social, "members": members,
                    "publishers": publishers })
        };
        let stray = |user: &str, state: &str, email_of_member: bool, after_copy: bool| {
            json!({ "user": user, "state": state, "password": null, "social": "kakao",
                    "email_of_member": email_of_member, "after_copy": after_copy, "logins": 1 })
        };
        assert_eq!(
            matched(&users, &logins),
            json!({ "members": 5, "logins": 6,
                    "found_by": { "id_and_email": 1, "id_alone": 1, "id_disabled": 1, "email_alone": 1, "none": 1 },
                    "ways_in": [way(false, None, None, 3, 1), way(false, None, Some("kakao"), 1, 1),
                                way(true, Some("argon2/5"), None, 1, 0)],
                    "without_member": [stray("left", "open", false, false), stray("none", "open", true, false),
                                       stray("none", "unconfirmed", false, true)] })
        );
        Ok(())
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn the_old_logins_are_counted_by_kind_and_no_hash_is_said() -> TestResult {
        run_in_disposable_database("old_logins", |pool| async move {
            sqlx::raw_sql(
                r#"CREATE TABLE realm (id varchar(36), name varchar(255));
                CREATE TABLE user_entity (id varchar(36), realm_id varchar(255), username varchar(255),
                    email varchar(255), email_verified boolean, enabled boolean, created_timestamp bigint);
                CREATE TABLE user_required_action (user_id varchar(36), required_action varchar(255));
                CREATE TABLE credential (user_id varchar(36), type varchar(255), credential_data text, secret_data text);
                CREATE TABLE federated_identity (user_id varchar(36), identity_provider varchar(255));
                INSERT INTO realm VALUES ('m', 'gongzzang-platform'), ('s', 'gongzzang-admin');
                INSERT INTO user_entity VALUES
                    ('1', 'm', 'one@example.com', 'One@example.com', true, true, 1),
                    ('2', 'm', 'two', NULL, false, true, 1),
                    ('4', 'm', 'four', NULL, true, true, 1), ('5', 'm', 'five', NULL, true, false, NULL),
                    ('3', 's', 'staff', 'staff@example.com', true, true, 1);
                INSERT INTO user_required_action VALUES ('4', 'UPDATE_PASSWORD'), ('4', 'VERIFY_EMAIL');
                INSERT INTO federated_identity VALUES ('2', 'kakao');
                INSERT INTO credential SELECT id, 'password',
                    '{"hashIterations":5,"algorithm":"argon2","additionalParameters":{}}',
                    '{"value":"synthetic-hash","salt":"synthetic-salt"}' FROM user_entity WHERE id IN ('1', '3');"#,
            )
            .execute(&pool)
            .await?;
            let mut conn = pool.acquire().await?;
            let counts = Value::Object(count(&mut conn, "public", &LOGIN_PROFILE).await?);
            assert_eq!(
                counts["passwords"],
                json!([{ "algorithm": "argon2", "iterations": "5", "parameters": {},
                         "hash_characters": 14, "passwords": 1 }])
            );
            assert_eq!(
                counts["sign_ins"],
                json!([{ "password": false, "providers": [], "logins": 1 },
                       { "password": false, "providers": ["kakao"], "logins": 1 },
                       { "password": true, "providers": [], "logins": 1 }])
            );
            assert_eq!(counts["realms"].as_array().map(Vec::len), Some(4));
            assert!(!counts.to_string().contains("synthetic"), "no hash leaves the database");
            let found = rows(&mut conn, "public", LOGIN_USERS).await?;
            let logins: Vec<Login> = people(found)?;
            let held: Vec<(&str, Option<&str>, Option<&str>)> = logins
                .iter()
                .map(|login| (login.state.as_str(), login.password.as_deref(), login.social.as_deref()))
                .collect();
            assert_eq!(
                held,
                [("open", Some("argon2/5"), None), ("unconfirmed", None, Some("kakao")),
                 ("action_pending", None, None), ("disabled", None, None)],
                "the staff's realm is not read"
            );
            Ok(())
        })
        .await
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_member_without_a_ci_is_counted_by_their_newest_verification() -> TestResult {
        run_in_disposable_database("old_members", |pool| async move {
            sqlx::raw_sql(
                "CREATE SCHEMA gz_core;
                CREATE TABLE gz_core.users (id int, active boolean, realm text, last_name text, first_name text,
                    email_address text, last_modified_at timestamptz DEFAULT '2026-12-18T00:00:00Z');
                CREATE TABLE gz_core.sale_property (author_user_id int, active boolean, review_status text);
                INSERT INTO gz_core.sale_property VALUES (2, true, 'APPROVED'), (2, true, 'APPROVED'),
                    (1, true, 'PENDING'), (3, false, 'APPROVED');
                CREATE TABLE gz_core.user_pass_verification (user_id int, version int, ci text, verified_name text,
                    phone_number text);
                INSERT INTO gz_core.users (id, active, realm, last_name, first_name) VALUES (1, true, 'GongzzangPlatform', 'a', 'b'),
                    (2, true, 'GongzzangPlatform', 'a', 'b'), (3, true, 'GongzzangPlatform', NULL, NULL),
                    (4, true, 'GongzzangPlatform', NULL, NULL), (5, false, 'GongzzangPlatform', 'a', 'b'),
                    (6, true, 'GongzzangAdmin', 'a', 'b');
                INSERT INTO gz_core.user_pass_verification VALUES (1, 1, NULL, 'a', '1'), (1, 2, 'synthetic', 'a', '1'),
                    (2, 1, ' ', NULL, '1'), (3, 1, NULL, NULL, '1');",
            )
            .execute(&pool)
            .await?;
            let mut conn = pool.acquire().await?;
            let asked: Vec<_> = PROFILE
                .into_iter()
                .filter(|(name, _)| ["without_ci", "published_listings"].contains(name))
                .collect();
            assert_eq!(
                Value::Object(count(&mut conn, "public", &asked).await?),
                json!({ "without_ci": [{ "members": 3, "verified_once": 2, "with_phone": 2,
                                         "with_name_and_phone": 1 }],
                        "published_listings": [{ "listings": 2, "authors": 1 }] })
            );
            let found = rows(&mut conn, "public", MEMBERS).await?;
            let users: Vec<Member> = people(found)?;
            let held: Vec<(&str, bool, bool)> = users
                .iter()
                .map(|user| (user.standing.as_str(), user.ci, user.publishes))
                .collect();
            assert_eq!(
                held,
                [("active", true, false), ("active", false, true), ("active", false, false),
                 ("active", false, false), ("left", false, false), ("staff", false, false)]
            );
            assert!(users.iter().all(|user| user.changed == Some(1_797_552_000_000)));
            Ok(())
        })
        .await
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn the_copys_listings_are_read_with_their_assets_and_no_one_is() -> TestResult {
        run_in_disposable_database("old_listings", |pool| async move {
            sqlx::raw_sql(
                "CREATE SCHEMA gz_core;
                CREATE TABLE gz_core.sale_property (id int, active boolean, review_status text, business_member_only boolean,
                    category text, transaction_method text, occupancy_status text, sale_price bigint, deposit bigint,
                    monthly_rent bigint, management_fee int, is_price_negotiable boolean, description_json jsonb,
                    available_from date, listing_source text, is_move_in_date_negotiable boolean, move_in_type text,
                    created_at timestamptz, last_modified_at timestamptz, deleted_at timestamptz, archived_at timestamptz,
                    transaction_completed_at timestamptz, contact_phone text);
                INSERT INTO gz_core.sale_property (id, active, review_status, business_member_only, deleted_at, contact_phone) VALUES
                    (1, true, 'APPROVED', true, NULL, '1'), (2, true, 'APPROVED', false, now(), NULL),
                    (3, true, 'PENDING', false, NULL, NULL), (4, false, 'APPROVED', false, NULL, NULL);
                CREATE TABLE gz_core.sale_property_photo (sale_property_id int, order_number int, file_key text);
                INSERT INTO gz_core.sale_property_photo VALUES (1, 2, 'b.jpg'), (1, 1, 'a.jpg');
                CREATE TABLE gz_core.sale_property_tag (sale_property_id int, order_number int, tag text);
                CREATE TABLE gz_core.sale_property_asset (id int, sale_property_id int, asset_type text, is_primary boolean,
                    order_number int, pnu text, building_register_key text, building_register_type text, category text,
                    options jsonb, multi_select_options jsonb, ho_name text, exclusive_area_sqm numeric, floor_type text,
                    floor_number int);
                INSERT INTO gz_core.sale_property_asset VALUES
                    (1, 1, 'BUILDING', true, 1, '9999910100100010000', 'k', NULL, NULL, '{\"BUILDING_HAS_PARKING\": true}',
                     '{\"VEHICLE_ACCESS\": [\"FIVE_TON\"]}'),
                    (2, 1, 'LAND', false, 2, '9999910100100010000', NULL, NULL, NULL, NULL, NULL);
                INSERT INTO gz_core.sale_property_asset VALUES
                    (3, 1, 'UNIT', false, 3, '9999910100100010000', '7', NULL, NULL, NULL, NULL, '801호', 26.5, 'GROUND', 8);
                CREATE TABLE gz_core.sale_property_asset_hoist_crane (sale_property_asset_id int, capacity_ton int,
                    structure_type text, operation_type text, lifting_height_m numeric, installation_type text,
                    order_number int, lifting_type text);
                INSERT INTO gz_core.sale_property_asset_hoist_crane (sale_property_asset_id, capacity_ton) VALUES (1, 5);",
            )
            .execute(&pool)
            .await?;
            let mut conn = pool.acquire().await?;
            let found = rows(&mut conn, "gz_core", gongzzang_listing_import::COPIED).await?;
            assert_eq!(found.as_array().map(Vec::len), Some(1));
            assert_eq!(found[0]["photos"], json!(["a.jpg", "b.jpg"]));
            let options = &found[0]["assets"][0]["building_options"];
            assert_eq!(options["BUILDING_HAS_PARKING"], json!(true));
            assert_eq!(options["VEHICLE_ACCESS"], json!(["FIVE_TON"]));
            assert_eq!(options["hoist_cranes"][0]["capacity_ton"], json!(5));
            assert_eq!(found[0]["assets"][1]["land_options"], json!({}));
            let unit = &found[0]["assets"][2];
            assert_eq!(
                ["ho_name", "exclusive_area_sqm", "floor_type", "floor_number"].map(|name| &unit[name]),
                [&json!("801호"), &json!(26.5), &json!("GROUND"), &json!(8)]
            );
            assert!(!found.to_string().contains("contact"));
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
