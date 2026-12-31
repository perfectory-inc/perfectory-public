//! Between a member's leaving and their erasure (`after_leave_days`): the erasure run holds them as left, also after a
//! restore took the leaving back, and deletes nothing of theirs but the papers that wait for no days; they come back as
//! they were until their erasing begins, and the run follows the ledger's newest record whichever way the store differs.
//! Of a return and an erasure at the same time one wins. One who asked not to wait is erased by an order the audit
//! record names.

use crate::shared;

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::erasure::{self, ErasureLedger, Order, Step, Stores, Terms};
use serde_json::{json, Value};
use shared::{rows, MemoryLedger, MemoryPapers, Shredded};
use sqlx::PgPool;
use uuid::{uuid, Uuid};

const WAITING: Uuid = uuid!("99999999-0000-7000-8000-000000000001");

/// The synthetic member [`WAITING`] with a contact, an office and a request for help buying.
const MEMBER: &str = "
INSERT INTO member.member (member_id, zitadel_sub) VALUES ('99999999-0000-7000-8000-000000000001', 'sub-waiting');
INSERT INTO member.contact_version (contact_id, version, member_id, name)
VALUES ('99999999-0000-7000-8000-000000000002', 1, '99999999-0000-7000-8000-000000000001', 'sealed');
INSERT INTO member.member_version (member_id, version, kind, contact_id)
VALUES ('99999999-0000-7000-8000-000000000001', 1, 'person', '99999999-0000-7000-8000-000000000002');
INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number)
VALUES ('99999999-0000-7000-8000-000000000003', 'brokerage', '99999', 'wait-0001');
INSERT INTO member.membership_version (organization_id, member_id, version, role, active, verified_through)
VALUES ('99999999-0000-7000-8000-000000000003', '99999999-0000-7000-8000-000000000001', 1, 'broker', true, 'staff');
INSERT INTO member.document (document_id, member_id, kind, object_key, sha256, media_type, bytes)
VALUES ('99999999-0000-7000-8000-000000000004', '99999999-0000-7000-8000-000000000001', 'seal_certificate',
        'business-documents/seal', repeat('a', 64), 'image/png', 1),
       ('99999999-0000-7000-8000-000000000005', '99999999-0000-7000-8000-000000000001', 'power_of_attorney',
        'business-documents/attorney', repeat('b', 64), 'image/png', 1);
INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent)
VALUES (1, '99999999-0000-7000-8000-000000000003', 'recipient-a', 0.5);
INSERT INTO member.deal_request (request_id, member_id, version, purpose, conditions, status, notice_version, terms_id, idempotency_key)
VALUES ('99999999-0000-7000-8000-000000000006', '99999999-0000-7000-8000-000000000001', 1, 'own_use', '{}', 'received', 1,
        'third-party-1', '99999999-0000-7000-8000-000000000006');";

/// A store with [`WAITING`] in it, who has not left, and what the erasure run works with.
struct World {
    admin: PgPool,
    member: PgPool,
    eraser: PgPool,
    ledger: MemoryLedger,
    keys: Shredded,
    papers: MemoryPapers,
}

impl World {
    async fn new(admin: PgPool) -> TestResult<Self> {
        rows::publish(
            &admin,
            &json!([rows::third_party("third-party-1", "2001-01-01")]),
        )
        .await?;
        sqlx::raw_sql(MEMBER).execute(&admin).await?;
        Ok(Self {
            member: login(&admin, "foundation_member").await?,
            eraser: login(&admin, "foundation_member_erase").await?,
            admin,
            ledger: MemoryLedger::default(),
            keys: Shredded::default(),
            papers: MemoryPapers::default(),
        })
    }

    async fn leave(&self) -> anyhow::Result<()> {
        erasure::left(&self.member, &self.ledger, WAITING).await
    }

    async fn come_back(&self) -> anyhow::Result<bool> {
        erasure::come_back(&self.member, &self.ledger, WAITING).await
    }

    /// The daily run's lines for `members`.
    async fn run(&self, members: &[Uuid], order: Option<Order<'_>>) -> anyhow::Result<Vec<Value>> {
        let stores = Stores {
            pool: &self.eraser,
            ledger: &self.ledger,
            keys: &self.keys,
            papers: &self.papers,
        };
        let terms = Terms {
            after_leave_days: 30,
            at_once: &["seal_certificate".to_owned()],
            order,
        };
        erasure::settle(&stores, members, &terms).await
    }

    /// The daily run's line for [`WAITING`].
    async fn night(&self) -> anyhow::Result<Value> {
        Ok(self.run(&[WAITING], None).await?.remove(0))
    }

    /// Whether [`WAITING`] is here, and how many rows of their contact are.
    async fn here(&self) -> sqlx::Result<(bool, i64)> {
        sqlx::query_as(
            "SELECT EXISTS (SELECT FROM member.acting_member WHERE member_id = $1), \
             (SELECT count(*) FROM member.contact_version WHERE member_id = $1)",
        )
        .bind(WAITING)
        .fetch_one(&self.admin)
        .await
    }

    /// Takes [`WAITING`]'s newest version back, as a restore or a write that failed after the ledger's would.
    async fn forget(&self) -> sqlx::Result<()> {
        sqlx::query(
            "DELETE FROM member.member_version WHERE member_id = $1 AND version = \
                     (SELECT max(version) FROM member.member_version WHERE member_id = $1)",
        )
        .bind(WAITING)
        .execute(&self.admin)
        .await?;
        Ok(())
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_waiting_to_be_erased_stays_left_after_a_restore_and_loses_only_what_waits_for_no_days(
) -> TestResult {
    run_in_production_database("member_waiting", |admin| async move {
        let world = World::new(admin).await?;
        world.leave().await?;
        for restored in [false, true] {
            if restored {
                world.forget().await?;
                sqlx::query("UPDATE member.deal_request SET status = 'received', end_reason = NULL, ended_at = NULL")
                    .execute(&world.admin)
                    .await?;
            }
            let nobody = Uuid::now_v7();
            world.ledger.append(nobody, 1, Step::Left).await?;
            assert_eq!(
                world.run(&[WAITING, nobody], None).await?,
                [
                    json!({ "member_id": WAITING, "waiting": true, "restored": restored, "papers": i32::from(!restored) }),
                    json!({ "member_id": nobody, "skipped": "unknown" }),
                ]
            );
            let held: (i64, i64, i64, String) = sqlx::query_as(
                "SELECT (SELECT count(*) FROM member.membership_current), \
                 (SELECT count(*) FROM member.membership_version), \
                 (SELECT count(*) FROM member.contact_version WHERE member_id = $1), \
                 (SELECT string_agg(kind, ',') FROM member.document)",
            )
            .bind(WAITING)
            .fetch_one(&world.admin)
            .await?;
            assert_eq!(
                held,
                (0, 1, 1, "power_of_attorney".to_owned()),
                "no place is theirs now, and nothing else of theirs is deleted"
            );
            let request: Option<String> = sqlx::query_scalar("SELECT end_reason FROM member.deal_request")
                .fetch_one(&world.admin)
                .await?;
            assert_eq!(request.as_deref(), Some("member_left"), "restored: {restored}");
        }
        assert_eq!(
            world.papers.deleted(),
            [(WAITING, Some("business-documents/seal".to_owned()))]
        );
        assert!(world.keys.taken().is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_who_came_back_stays_and_their_next_leaving_counts_its_own_days() -> TestResult {
    run_in_production_database("member_returned", |admin| async move {
        let world = World::new(admin).await?;
        assert!(
            !world.come_back().await?,
            "one who never left does not come back"
        );
        world.leave().await?;
        assert_eq!(world.here().await?, (false, 1));
        assert!(world.come_back().await?);
        assert!(world.come_back().await?, "a second time changes nothing");
        // Their first leaving's days are long over: neither night takes them for gone.
        world.ledger.age(WAITING, 31);
        for _ in 0..2 {
            assert_eq!(
                world.night().await?,
                json!({ "member_id": WAITING, "returned": true, "restored": false })
            );
            assert_eq!(world.here().await?, (true, 1));
        }
        // They leave again: thirty days from now, not from the first time.
        world.leave().await?;
        world.ledger.age(WAITING, 29);
        assert_eq!(world.night().await?["waiting"], json!(true));
        world.ledger.age(WAITING, 1);
        assert_eq!(world.night().await?["deleted"]["contact_version"], json!(1));
        assert_eq!(world.here().await?, (false, 0));
        assert_eq!(
            world.ledger.steps(WAITING),
            [Step::Left, Step::Returned, Step::Left, Step::Erasing]
        );
        assert!(
            !world.come_back().await?,
            "nothing brings an erased member back"
        );
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT action FROM member.audit_event WHERE object_id = $1 ORDER BY event_id",
        )
        .bind(WAITING.to_string())
        .fetch_all(&world.admin)
        .await?;
        assert_eq!(
            events,
            ["member.withdraw", "member.rejoin", "member.withdraw"]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_store_follows_the_ledger_after_a_write_that_reached_only_the_ledger() -> TestResult {
    run_in_production_database("member_ledger_first", |admin| async move {
        let world = World::new(admin).await?;
        world.ledger.append(WAITING, 1, Step::Left).await?;
        assert_eq!(world.night().await?["restored"], json!(true));
        assert_eq!(world.here().await?, (false, 1));
        world.ledger.append(WAITING, 2, Step::Returned).await?;
        assert_eq!(
            world.night().await?,
            json!({ "member_id": WAITING, "returned": true, "restored": true })
        );
        assert_eq!(world.here().await?, (true, 1));
        // A ledger that does not answer: nothing of the member changes, though their days are over.
        world.leave().await?;
        world.ledger.age(WAITING, 30);
        world.ledger.darken(WAITING, true);
        assert_eq!(
            world.night().await?,
            json!({ "member_id": WAITING, "unreadable": true })
        );
        assert_eq!(world.here().await?, (false, 1));
        assert!(world.keys.taken().is_empty());
        world.ledger.darken(WAITING, false);
        // An erasing that stopped before the store's: they do not come back, and the next run finishes it at once.
        world.ledger.append(WAITING, 4, Step::Erasing).await?;
        assert!(!world.come_back().await?);
        assert_eq!(world.night().await?["deleted"]["contact_version"], json!(1));
        assert_eq!(world.keys.taken(), [WAITING]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn of_a_return_and_an_erasure_at_the_same_time_one_wins() -> TestResult {
    for return_first in [true, false] {
        run_in_production_database("member_race", move |admin| async move {
            let world = World::new(admin).await?;
            world.leave().await?;
            world.ledger.age(WAITING, 30);
            // Both read the ledger while the other is at it, unless one waits for the other.
            let (back, line) = if return_first {
                tokio::join!(world.come_back(), world.night())
            } else {
                let (line, back) = tokio::join!(world.night(), world.come_back());
                (back, line)
            };
            let (back, line) = (back?, line?);
            assert_eq!(back, line["returned"] == json!(true), "{line}");
            assert_eq!(
                !back,
                line["deleted"]["contact_version"] == json!(1),
                "{line}"
            );
            assert_eq!(world.here().await?, (back, i64::from(back)));
            assert_eq!(world.keys.taken().is_empty(), back);
            Ok(())
        })
        .await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn one_who_asked_not_to_wait_is_erased_by_an_order_the_audit_record_names() -> TestResult {
    run_in_production_database("member_order", |admin| async move {
        let world = World::new(admin).await?;
        world.leave().await?;
        let order = Order {
            members: &[WAITING],
            by: "github:99999",
            reason: "they asked",
        };
        let lines = world.run(&[WAITING], Some(order)).await?;
        assert_eq!(lines[0]["deleted"]["contact_version"], json!(1));
        let orders: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT object_id, actor_external, reason FROM member.audit_event WHERE action = 'member.erase'",
        )
        .fetch_all(&world.admin)
        .await?;
        assert_eq!(orders, [(WAITING.to_string(), "github:99999".to_owned(), "they asked".to_owned())]);
        Ok(())
    })
    .await
}
