//! The daily standing run on the migrated schema, as the member service's role with its grants, over a synthetic
//! roster and a fake tax office: an office the roster left out of two files in a row or holds as 폐업 ends its places, one
//! it holds as 휴업 or 업무정지 keeps them; a closed business's places end, a suspended one's stay, an unknown number is only
//! counted; a business joined under a broker office's trade name in an open roster office's building ends. A second run
//! changes nothing, and an empty roster ends nothing. A number merged into its head office's ends nothing and is told
//! once; a preview says what the run then does, and keeps nothing.
//! What the listing service shows and ends by (`member.organization_open`, `member.organization`): an office the
//! roster holds open with a member and a business with a representative and no suspended or closed standing are open.

mod shared;

use std::collections::HashMap;

use async_trait::async_trait;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    membership::Role,
    nts::{BusinessStatus, Registered},
    organization::Kind,
    schema,
    standing::{check, preview, Changed, StandingReport, Why},
    Queries,
};
use shared::rows::{
    end, load, not_the_newest, one_place, organization, place, read_again, roster_office,
    tax_office_says, SIGUNGU,
};
use sqlx::PgPool;
use uuid::Uuid;

/// The tax office: 9999900001 and 11 open, 02 suspended, 03 and 13 closed, 08, 18 and 28 merged into their head office's,
/// every other number unknown.
struct TestTaxOffice;

#[async_trait]
impl BusinessStatus for TestTaxOffice {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        Ok(match business_no {
            "9999900001" | "9999900011" => Registered::Open,
            "9999900002" => Registered::Suspended,
            "9999900003" | "9999900013" => Registered::Closed,
            "9999900008" | "9999900018" | "9999900028" => Registered::Merged,
            _ => Registered::NoMatch,
        })
    }
}

/// A tax office that never answers in time.
struct SilentTaxOffice;

#[async_trait]
impl BusinessStatus for SilentTaxOffice {
    async fn status(&self, _business_no: &str) -> anyhow::Result<Registered> {
        anyhow::bail!("the tax office could not be reached (timeout: true)")
    }
}

async fn member(pool: &PgPool) -> TestResult<Uuid> {
    let member_id = Uuid::now_v7();
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(format!("sub-{member_id}"))
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
    )
    .bind(member_id)
    .execute(pool)
    .await?;
    Ok(member_id)
}

/// `name` as the 대표 of the office on the roster: the row's id.
async fn roster_person(pool: &PgPool, load: i64, office: &str, name: &str) -> TestResult<i64> {
    shared::rows::roster_person(pool, load, office, (name, "공인중개사", Some("대표"))).await
}

async fn retire(pool: &PgPool, table: &str, registration_no: &str, by: i64) -> TestResult {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE member.{table} SET retired_by_load_id = $1 WHERE registration_no = $2 AND retired_by_load_id IS NULL"
    )))
    .bind(by)
    .bind(registration_no)
    .execute(pool)
    .await?;
    Ok(read_again(pool).await?)
}

/// `member_id` in the office `number` as `role`, proved by the roster row `row` or put there by staff.
async fn office_member(
    pool: &PgPool,
    number: &str,
    member_id: Uuid,
    row: Option<i64>,
    role: Role,
) -> TestResult<Uuid> {
    let organization_id = organization(pool, Kind::Brokerage, number).await?;
    sqlx::query(
        "INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through, \
                roster_person_id) VALUES ($1, $2, 1, $3, true, $4, $5)",
    )
    .bind(organization_id)
    .bind(member_id)
    .bind(role)
    .bind(if row.is_some() { "roster" } else { "staff" })
    .bind(row)
    .execute(pool)
    .await?;
    Ok(organization_id)
}

async fn business_member(
    pool: &PgPool,
    number: &str,
    member_id: Uuid,
    through: &str,
) -> TestResult<Uuid> {
    let organization_id = organization(pool, Kind::Business, number).await?;
    place(
        pool,
        organization_id,
        member_id,
        Role::Representative,
        through,
    )
    .await?;
    Ok(organization_id)
}

/// The claim `member_id` joined `organization_id` on, under `trade_name`, its address placed at `place-of-office`.
async fn joined_claim(
    pool: &PgPool,
    member_id: Uuid,
    organization_id: Uuid,
    trade_name: &str,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, organization_id, opened_on, \
                trade_name, address, address_unit, place_id, placed_at) \
         SELECT $1, $2, 'business', registration_number, 'joined', $3, '2020-01-01', $4, '합성시 합성로 1, 3층 301호', \
                '3층 301호', 'place-of-office', now() FROM member.workplace WHERE organization_id = $3",
    )
    .bind(Uuid::now_v7())
    .bind(member_id)
    .bind(organization_id)
    .bind(trade_name)
    .execute(pool)
    .await?;
    Ok(())
}

async fn count(pool: &PgPool, query: &'static str) -> sqlx::Result<i64> {
    sqlx::query_scalar(query).fetch_one(pool).await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One run's story over one roster, in order.
#[allow(clippy::too_many_lines)]
async fn the_roster_and_the_tax_office_end_the_memberships_they_no_longer_bear_out() -> TestResult {
    run_in_production_database("member_standing", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        let first = load(&admin).await?;
        for (office, status) in [
            ("99999-2026-00001", "영업중"),
            ("99999-2026-00002", "업무정지"),
            ("99999-2026-00003", "영업중"),
            ("99999-2026-00005", "휴업"),
            ("99999-2026-00007", "폐업"),
        ] {
            roster_office(&admin, first, office, status).await?;
        }
        office_member(&admin, "99999-2026-00007", member(&admin).await?, None, Role::Broker).await?;
        let kept = roster_person(&admin, first, "99999-2026-00001", "합성 가").await?;
        let gone = roster_person(&admin, first, "99999-2026-00001", "합성 나").await?;
        let stopped = roster_person(&admin, first, "99999-2026-00002", "합성 다").await?;
        let closed = roster_person(&admin, first, "99999-2026-00003", "합성 라").await?;
        let resting = roster_person(&admin, first, "99999-2026-00005", "합성 마").await?;
        let m: Vec<Uuid> = {
            let mut m = Vec::new();
            for _ in 0..12 {
                m.push(member(&admin).await?);
            }
            m
        };
        let open_office = office_member(&admin, "99999-2026-00001", m[0], Some(kept), Role::Broker).await?;
        office_member(&admin, "99999-2026-00001", m[1], Some(gone), Role::Representative).await?;
        // A broker the roster no longer lists stays: only the representative takes them out.
        let left = roster_person(&admin, first, "99999-2026-00001", "합성 바").await?;
        let stays = member(&admin).await?;
        office_member(&admin, "99999-2026-00001", stays, Some(left), Role::Broker).await?;
        office_member(&admin, "99999-2026-00001", m[2], None, Role::Broker).await?;
        let stopped_office = office_member(&admin, "99999-2026-00002", m[3], Some(stopped), Role::Broker).await?;
        let left_out = office_member(&admin, "99999-2026-00003", m[4], Some(closed), Role::Broker).await?;
        let never_held = office_member(&admin, "99999-2026-00004", m[5], None, Role::Broker).await?;
        let resting_office = office_member(&admin, "99999-2026-00005", m[6], Some(resting), Role::Broker).await?;
        // The next load: office 3 closed, 합성 나 and 합성 바 left office 1, 합성 가's row reloaded.
        let second = load(&admin).await?;
        retire(&admin, "real_estate_broker_office", "99999-2026-00003", second).await?;
        retire(&admin, "real_estate_broker_member", "99999-2026-00001", second).await?;
        roster_person(&admin, second, "99999-2026-00001", "합성 가").await?;
        let open = business_member(&admin, "9999900001", m[7], "nts").await?;
        let suspended = business_member(&admin, "9999900002", m[8], "nts").await?;
        business_member(&admin, "9999900003", m[9], "nts").await?;
        business_member(&admin, "9999900003", m[10], "import").await?;
        business_member(&admin, "9999900004", m[11], "nts").await?;
        // An open roster office at a place and 동·층·호: the business joined there under a broker office's trade name
        // ends, the one under another trade name stays.
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, office_name, \
                 status_code, status_name, place_id, address_unit, loaded_by_load_id) \
             VALUES ($1, '99999-2026-00006', '99999202600006', '합성 공인중개사사무소', '1', '영업중', 'place-of-office', \
                 '3층 301호', $2)",
        )
        .bind(SIGUNGU)
        .bind(second)
        .execute(&admin)
        .await?;
        let broker = member(&admin).await?;
        business_member(&admin, "9999900001", broker, "nts").await?;
        joined_claim(&admin, broker, open, "합성 공인중개사 사무소").await?;
        // Its claim was placed at a number the registry then found to be the office's place.
        one_place(&admin, "place-that-was", "place-of-office").await?;
        sqlx::query("UPDATE member.claim SET place_id = 'place-that-was' WHERE member_id = $1")
            .bind(broker)
            .execute(&admin)
            .await?;
        joined_claim(&admin, m[7], open, "합성 상회").await?;
        let queries = Queries::from_contract(&schema()?)?;

        let report = check(&runner, &TestTaxOffice, &queries).await?;
        // Office 3 is left out of one load only: its members stay until the next leaves it out too.
        assert_eq!(
            report,
            StandingReport {
                brokerage_ended: 1,
                representatives_off_roster: 1,
                businesses_asked: 4,
                workplaces_asked: 4,
                businesses_changed: 3,
                businesses_paused: 1,
                businesses_merged: 0,
                corporations_in_two: 0,
                businesses_unknown: 1,
                business_ended: 2,
                business_ended_broker_office: 1,
                deal_requests_asked: 0,
                ..StandingReport::default()
            }
        );
        let held: Vec<Uuid> = sqlx::query_scalar(
            "SELECT member_id FROM member.membership_current ORDER BY 1",
        )
        .fetch_all(&admin)
        .await?;
        // The representative the roster dropped (m[1]) stays too: the roster is only counted for them.
        let mut expected = vec![m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[11], stays];
        expected.sort();
        assert_eq!(held, expected);
        assert_eq!(
            count(&admin, "SELECT count(*) FROM audit.event WHERE source = 'member' AND action = 'membership.end'").await?,
            4
        );

        let told: Vec<(String, i64)> = sqlx::query_as(
            "SELECT target_kind || ' ' || (detail->>'place'), count(*) FROM member.notification \
             WHERE kind = 'membership_changed' GROUP BY 1 ORDER BY 1",
        )
        .fetch_all(&admin)
        .await?;
        let told: Vec<(&str, i64)> = told.iter().map(|(what, count)| (what.as_str(), *count)).collect();
        assert_eq!(told, [("brokerage closed", 1), ("business broker_office", 1), ("business closed", 2)]);

        // An office the roster holds paused keeps its members, and lists nothing.
        let halted = [resting_office, stopped_office, left_out, never_held, suspended];
        let asked = [&halted[..], &[open_office, open][..]].concat();
        let standing = stands(&runner, &asked).await?;
        assert!(halted.iter().all(|id| standing[id] == "stopped"), "{standing:?}");
        assert_eq!((standing[&open_office].as_str(), standing[&open].as_str()), ("open", "open"));

        // The same file loaded again closes nothing, with rows added to it neither.
        sqlx::query(
            "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id, office_watermark, \
                 member_watermark, changed_offices, inserted_rows, retired_rows, completes_load, \
                 office_file) \
             SELECT office_snapshot_id, member_snapshot_id, '2100-01-01 00:00:00', member_watermark, 3, 3, 0, true, \
                    office_file \
               FROM member.real_estate_broker_lookup_load WHERE id = $1",
        )
        .bind(second)
        .execute(&admin)
        .await?;
        assert_eq!(stands(&runner, &[left_out]).await?[&left_out], "stopped");

        // A second run after a file that leaves office 3 out again ends its membership, and keeps no standing again.
        load(&admin).await?;
        let again = check(&runner, &TestTaxOffice, &queries).await?;
        assert_eq!(
            again,
            StandingReport {
                brokerage_ended: 1,
                representatives_off_roster: 1,
                businesses_asked: 3,
                workplaces_asked: 3,
                businesses_paused: 1,
                businesses_unknown: 1,
                ..StandingReport::default()
            }
        );

        assert_eq!(not_the_newest(&admin).await?, 0);

        // A tax office that does not answer fails the run: no standing is kept and no place ends.
        let kept = "SELECT (SELECT count(*) FROM member.workplace_standing) + (SELECT count(*) FROM member.membership_current)";
        let before = count(&admin, kept).await?;
        assert!(check(&runner, &SilentTaxOffice, &queries).await.is_err());
        assert_eq!(count(&admin, kept).await?, before);

        // A roster load gone wrong (no office at all) ends nothing.
        let empty = load(&admin).await?;
        sqlx::query("UPDATE member.real_estate_broker_office SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL")
            .bind(empty)
            .execute(&admin)
            .await?;
        assert!(check(&runner, &TestTaxOffice, &queries).await.is_err());
        assert_eq!(
            count(&admin, "SELECT count(*) FROM member.membership_current WHERE kind = 'brokerage'").await?,
            7
        );
        Ok(())
    })
    .await
}

/// Every row the standing run may write, as one text.
async fn kept(pool: &PgPool) -> sqlx::Result<String> {
    sqlx::query_scalar(
        "SELECT concat_ws('/', \
             (SELECT string_agg(t::text, ',' ORDER BY t::text) FROM member.workplace_standing t), \
             (SELECT string_agg(t::text, ',' ORDER BY t::text) FROM member.membership t), \
             (SELECT string_agg(t::text, ',' ORDER BY t::text) FROM member.membership_version t), \
             (SELECT string_agg(t::text, ',' ORDER BY t::text) FROM member.notification t), \
             (SELECT string_agg(t::text, ',' ORDER BY t::text) FROM audit.event t))",
    )
    .fetch_one(pool)
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_merged_number_ends_nothing_and_a_preview_says_what_the_run_does_and_keeps_none_of_it(
) -> TestResult {
    run_in_production_database("member_standing_preview", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        roster_office(&admin, load(&admin).await?, "99999-2026-00001", "영업중").await?;
        let (first, second) = (member(&admin).await?, member(&admin).await?);
        let open = business_member(&admin, "9999900001", member(&admin).await?, "nts").await?;
        let suspended = business_member(&admin, "9999900002", member(&admin).await?, "nts").await?;
        let closed = business_member(&admin, "9999900003", member(&admin).await?, "import").await?;
        let merged = business_member(&admin, "9999900008", first, "import").await?;
        business_member(&admin, "9999900008", second, "nts").await?;
        // What it held suspended before goes on under the head office's number.
        tax_office_says(&admin, merged, "paused").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let told = "SELECT member_id, target_kind, target_id FROM member.notification WHERE kind = 'business_number_merged' ORDER BY 1";

        let before = kept(&admin).await?;
        let would = preview(&runner, &TestTaxOffice, &queries).await?;
        assert_eq!(kept(&admin).await?, before, "a preview keeps nothing and tells no one");
        let mut changed = [
            Changed { organization_id: suspended, why: Why::Paused, open: false },
            Changed { organization_id: closed, why: Why::Closed, open: false },
            Changed { organization_id: merged, why: Why::Merged, open: true },
        ];
        changed.sort_by_key(|one| one.organization_id);
        assert_eq!(would.organizations, changed);

        let did = check(&runner, &TestTaxOffice, &queries).await?;
        assert_eq!(did, would.report, "the run does what its preview said");
        let expected = StandingReport {
            businesses_asked: 4,
            workplaces_asked: 4,
            businesses_changed: 4,
            businesses_paused: 1,
            businesses_merged: 1,
            business_ended: 1,
            ..StandingReport::default()
        };
        assert_eq!(did, expected);
        let standing = stands(&runner, &[open, suspended, closed, merged]).await?;
        let of = |id: &Uuid| standing[id].as_str();
        assert_eq!((of(&open), of(&suspended), of(&closed), of(&merged)), ("open", "stopped", "closed", "open"));

        // It is merged tomorrow too, and told of no more.
        let again = check(&runner, &TestTaxOffice, &queries).await?;
        assert_eq!((again.businesses_merged, again.businesses_changed), (1, 0));
        let heard: Vec<(Uuid, String, String)> = sqlx::query_as(told).fetch_all(&admin).await?;
        let mut whom = [first, second];
        whom.sort();
        assert_eq!(heard, whom.map(|id| (id, "business".to_owned(), merged.to_string())));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_business_stands_while_one_of_its_workplaces_does() -> TestResult {
    run_in_production_database("member_standing_workplaces", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        roster_office(&admin, load(&admin).await?, "99999-2026-00001", "영업중").await?;
        // Of each: a number the tax office says one thing of, and one of which it says another.
        let mut of = Vec::new();
        for (first, second) in [
            ("9999900001", "9999900003"),
            ("9999900011", "9999900008"),
            ("9999900013", "9999900028"),
            ("9999900002", "9999900018"),
        ] {
            let id = business_member(&admin, first, member(&admin).await?, "nts").await?;
            sqlx::query("INSERT INTO member.workplace (registration_number, organization_id) VALUES ($1, $2)")
                .bind(second)
                .bind(id)
                .execute(&admin)
                .await?;
            of.push(id);
        }
        let [one_closed, one_merged, rest_closed, rest_paused] = of[..] else {
            return Err("four businesses".into());
        };
        let queries = Queries::from_contract(&schema()?)?;
        let report = check(&runner, &TestTaxOffice, &queries).await?;
        let expected = StandingReport {
            businesses_asked: 4,
            workplaces_asked: 8,
            businesses_changed: 8,
            businesses_paused: 1,
            // One whose other workplace is open is asked for no other number.
            businesses_merged: 1,
            business_ended: 1,
            ..StandingReport::default()
        };
        assert_eq!(report, expected);
        let standing = stands(&runner, &of).await?;
        for (id, said) in [
            (one_closed, "open"),
            (one_merged, "open"),
            (rest_closed, "closed"),
            (rest_paused, "stopped"),
        ] {
            assert_eq!(standing[&id], said);
        }
        assert_eq!(not_the_newest(&admin).await?, 0);
        let told: Vec<String> = sqlx::query_scalar(
            "SELECT target_id FROM member.notification WHERE kind = 'business_number_merged'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(told, [rest_paused.to_string()]);
        Ok(())
    })
    .await
}

/// [`TestTaxOffice`], which does not answer of a batch with `9999800001` in it.
struct HalfTaxOffice;

#[async_trait]
impl BusinessStatus for HalfTaxOffice {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        anyhow::ensure!(
            business_no != "9999800001",
            "the tax office asked to slow down"
        );
        TestTaxOffice.status(business_no).await
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_batch_the_tax_office_does_not_answer_holds_back_no_other_and_fails_the_run() -> TestResult
{
    run_in_production_database("member_standing_half", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        roster_office(&admin, load(&admin).await?, "99999-2026-00001", "영업중").await?;
        let unanswered =
            business_member(&admin, "9999800001", member(&admin).await?, "nts").await?;
        sqlx::query(
            "INSERT INTO member.workplace (registration_number, organization_id) \
             SELECT (9999800000 + n)::text, $1 FROM generate_series(2, 100) n",
        )
        .bind(unanswered)
        .execute(&admin)
        .await?;
        let closed = business_member(&admin, "9999900003", member(&admin).await?, "nts").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let failed = check(&runner, &HalfTaxOffice, &queries).await;
        assert!(failed.is_err_and(|error| error.to_string().contains("slow down")));
        let held: Vec<Uuid> =
            sqlx::query_scalar("SELECT organization_id FROM member.membership_current")
                .fetch_all(&admin)
                .await?;
        assert_eq!(held, [unanswered]);
        assert_eq!(stands(&runner, &[closed]).await?[&closed], "closed");
        Ok(())
    })
    .await
}

/// How each of `asked` stands to who shows or ends its listings: `open`, `closed` for good, or `stopped`.
async fn stands(pool: &PgPool, asked: &[Uuid]) -> sqlx::Result<HashMap<Uuid, String>> {
    let said: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, CASE WHEN EXISTS (SELECT FROM member.organization_open o WHERE o.organization_id = id) THEN 'open' \
                         WHEN EXISTS (SELECT FROM member.organization s WHERE s.organization_id = id \
                                      AND s.standing = 'closed') THEN 'closed' ELSE 'stopped' END \
         FROM unnest($1::uuid[]) AS id",
    )
    .bind(asked)
    .fetch_all(pool)
    .await?;
    Ok(said.into_iter().collect())
}

/// A complete load of the roster from before a load named its file.
async fn load_naming_no_file(pool: &PgPool) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id, office_watermark, \
             member_watermark, changed_offices, inserted_rows, retired_rows, completes_load) \
         SELECT 1, 1, day, day, 1, 1, 0, true \
           FROM (SELECT to_char(timestamp '2098-01-01' + count(*) * interval '1 day', 'YYYY-MM-DD HH24:MI:SS') AS day \
                   FROM member.real_estate_broker_lookup_load) next \
         RETURNING id",
    )
    .fetch_one(pool)
    .await?)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_lister_is_open_only_while_the_roster_or_the_tax_office_and_its_members_bear_it_out(
) -> TestResult {
    run_in_production_database("member_lister_standing", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        let first = load(&admin).await?;
        for (office, status) in [
            ("99999-2026-00001", "영업중"),
            ("99999-2026-00002", "휴업연장"),
            ("99999-2026-00003", "폐업"),
            ("99999-2026-00005", "영업중"),
            ("99999-2026-00006", "업무정지"),
        ] {
            roster_office(&admin, first, office, status).await?;
        }
        let mut offices = Vec::new();
        for office in ["99999-2026-00001", "99999-2026-00002", "99999-2026-00003", "99999-2026-00004", "99999-2026-00005", "99999-2026-00006"] {
            offices.push(office_member(&admin, office, member(&admin).await?, None, Role::Broker).await?);
        }
        // Office 5's only member left it.
        let last: Uuid = sqlx::query_scalar("SELECT member_id FROM member.membership WHERE organization_id = $1")
            .bind(offices[4])
            .fetch_one(&admin)
            .await?;
        end(&admin, offices[4], last).await?;
        let open = business_member(&admin, "9999900001", member(&admin).await?, "nts").await?;
        let suspended = business_member(&admin, "9999900002", member(&admin).await?, "nts").await?;
        tax_office_says(&admin, suspended, "paused").await?;
        let unknown = Uuid::now_v7();

        let asked = [offices.clone(), vec![open, suspended, unknown]].concat();
        let answer = stands(&runner, &asked).await?;
        for id in [offices[1], offices[3], offices[4], offices[5], suspended, unknown] {
            assert_eq!(answer[&id], "stopped");
        }
        assert_eq!((answer[&offices[0]].as_str(), answer[&open].as_str(), answer[&offices[2]].as_str()), ("open", "open", "closed"));
        let of = |id: Uuid| {
            let runner = runner.clone();
            async move { stands(&runner, &[id]).await.map(|answer| answer[&id].clone()) }
        };
        tax_office_says(&admin, suspended, "closed").await?;
        assert_eq!(of(suspended).await?, "closed");
        // An office one file left out is stopped, two in a row closed; a load that names no file may be of the same file as
        // one that does, and counts among its like alone. One held under another district now is not closed,
        // and another office of the same number there says nothing of it.
        let second = load_naming_no_file(&admin).await?;
        // The 업무정지 over, the office is open again with the members it had.
        retire(&admin, "real_estate_broker_office", "99999-2026-00006", second).await?;
        roster_office(&admin, second, "99999-2026-00006", "영업중").await?;
        assert_eq!(of(offices[5]).await?, "open");
        retire(&admin, "real_estate_broker_office", "99999-2026-00001", second).await?;
        assert_eq!(of(offices[0]).await?, "stopped");
        load(&admin).await?;
        assert_eq!(of(offices[0]).await?, "stopped");
        let third = load_naming_no_file(&admin).await?;
        assert_eq!(of(offices[0]).await?, "closed");
        for (district, name, said) in [("99997", "합성 남의 사무소", "closed"), ("99998", "합성중개사무소", "stopped")] {
            sqlx::query(
                "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                     office_name, status_code, status_name, loaded_by_load_id) \
                 VALUES ($1, '99999-2026-00001', '99999202600001', $2, '1', '영업중', $3)",
            )
            .bind(district)
            .bind(name)
            .bind(third)
            .execute(&admin)
            .await?;
            read_again(&admin).await?;
            assert_eq!(of(offices[0]).await?, said);
        }
        // Closed under that district too, it is closed.
        let fourth = load(&admin).await?;
        retire(&admin, "real_estate_broker_office", "99999-2026-00001", fourth).await?;
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                 status_code, status_name, loaded_by_load_id) \
             VALUES ('99998', '99999-2026-00001', '99999202600001', '1', '폐업', $1)",
        )
        .bind(fourth)
        .execute(&admin)
        .await?;
        read_again(&admin).await?;
        assert_eq!(of(offices[0]).await?, "closed");
        assert_eq!(not_the_newest(&admin).await?, 0);
        Ok(())
    })
    .await
}
