//! `PgListingRepository` integration tests: aggregate round-trip, `OCC`,
//! listing repository projections, SP5-iv transactional `audit_log` /
//! `outbox_event` 검증.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
#![cfg(feature = "integration")]

mod common;
#[path = "listing_integration/status_price_history.rs"]
mod status_price_history;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use gongzzang_persistence::listing::PgListingRepository;
use gongzzang_persistence::user::PgUserRepository;
use listing_domain::entity::Listing;
use listing_domain::repository::{ListingRepository, RepoError};
use shared_kernel::area::AreaM2;
use shared_kernel::description::Description;
use shared_kernel::domain_event::DomainEvent;
use shared_kernel::email::Email;
use shared_kernel::id::{Id, UserMarker};
use shared_kernel::listing_status::ListingStatus;
use shared_kernel::listing_title::ListingTitle;
use shared_kernel::listing_type::ListingType;
use shared_kernel::money::MoneyKrw;
use shared_kernel::mutation::MutationContext;
use shared_kernel::pnu::Pnu;
use shared_kernel::transaction_type::TransactionType;
use user_domain::entity::{User, UserKind};
use user_domain::repository::UserRepository;

use common::{setup_test_pool, test_ctx, truncate_all};

/// 테스트용 단순 도메인 이벤트.
#[derive(Debug)]
struct TestEvent {
    event_type: &'static str,
    aggregate_id: String,
    payload: serde_json::Value,
    occurred_at: DateTime<Utc>,
}

impl DomainEvent for TestEvent {
    fn event_type(&self) -> &'static str {
        self.event_type
    }
    fn aggregate_id(&self) -> String {
        self.aggregate_id.clone()
    }
    fn payload(&self) -> serde_json::Value {
        self.payload.clone()
    }
    fn occurred_at(&self) -> DateTime<Utc> {
        self.occurred_at
    }
}

async fn seed_owner(pool: &sqlx::PgPool, zsub: &str, email: &str) -> Id<UserMarker> {
    let repo = PgUserRepository::new(pool.clone());
    let now = Utc::now();
    let owner = User::try_new(
        Id::new(),
        zsub,
        Email::try_new(email).unwrap(),
        "Owner",
        UserKind::Individual,
        now,
    )
    .unwrap();
    let owner_id = owner.id.clone();
    repo.save(&owner, test_ctx()).await.unwrap();
    owner_id
}

fn make_listing_sale(owner_id: Id<UserMarker>) -> Listing {
    let now = Utc::now();
    Listing::try_new_draft(
        Id::new(),
        owner_id,
        Pnu::try_new("9999900101100070000").unwrap(),
        ListingType::Factory,
        TransactionType::Sale,
        MoneyKrw::try_new(500_000_000).unwrap(),
        None,
        None,
        AreaM2::try_new(330.58).unwrap(),
        ListingTitle::try_new("합성 공장 매물 (테스트)").unwrap(),
        Description::try_new("샘플 설명").unwrap(),
        now,
    )
    .expect("listing")
}

#[tokio::test]
async fn round_trip_listing_without_product_coordinate() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-1", "owner1@example.com").await;
    let repo = PgListingRepository::new(pool);

    let listing = make_listing_sale(owner);
    repo.save(&listing, test_ctx()).await.expect("save");

    let fetched = repo.find(&listing.id).await.expect("find").expect("Some");
    assert_eq!(fetched.id.as_str(), listing.id.as_str());
    assert_eq!(fetched.owner_id.as_str(), listing.owner_id.as_str());
    assert_eq!(fetched.listing_type, ListingType::Factory);
    assert_eq!(fetched.transaction_type, TransactionType::Sale);
    assert_eq!(fetched.status, ListingStatus::Draft);
    assert_eq!(fetched.version, 1);
    assert_eq!(fetched.title.as_str(), listing.title.as_str());
    assert_eq!(fetched.description.as_str(), listing.description.as_str());
    assert!((fetched.area.as_f64() - listing.area.as_f64()).abs() < 0.01);
}

#[tokio::test]
async fn find_by_owner_returns_owner_listings() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-3", "owner3@example.com").await;
    let repo = PgListingRepository::new(pool);

    let l1 = make_listing_sale(owner.clone());
    let l2 = make_listing_sale(owner.clone());
    repo.save(&l1, test_ctx()).await.unwrap();
    repo.save(&l2, test_ctx()).await.unwrap();

    let results = repo.find_by_owner(&owner, None).await.expect("ok");
    assert_eq!(results.len(), 2);
}

#[tokio::test]
async fn find_by_owner_with_status_filter() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-4", "owner4@example.com").await;
    let repo = PgListingRepository::new(pool);

    let l1 = make_listing_sale(owner.clone());
    repo.save(&l1, test_ctx()).await.unwrap();

    // Draft 만 있음.
    let drafts = repo
        .find_by_owner(&owner, Some(ListingStatus::Draft))
        .await
        .unwrap();
    assert_eq!(drafts.len(), 1);

    let actives = repo
        .find_by_owner(&owner, Some(ListingStatus::Active))
        .await
        .unwrap();
    assert_eq!(actives.len(), 0);
}

#[tokio::test]
async fn find_nonexistent_returns_none() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let repo = PgListingRepository::new(pool);
    let id = Id::new();
    let fetched = repo.find(&id).await.expect("find");
    assert!(fetched.is_none());
}

#[tokio::test]
async fn occ_version_mismatch_returns_conflict() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-5", "owner5@example.com").await;
    let repo = PgListingRepository::new(pool);

    let mut listing = make_listing_sale(owner);
    repo.save(&listing, test_ctx()).await.unwrap();
    listing.version = 99;
    let err = repo.save(&listing, test_ctx()).await.unwrap_err();
    assert!(matches!(err, RepoError::Conflict));
}

#[tokio::test]
async fn update_bumps_version() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-6", "owner6@example.com").await;
    let repo = PgListingRepository::new(pool);

    let mut listing = make_listing_sale(owner);
    repo.save(&listing, test_ctx()).await.unwrap();

    listing.version = 2;
    repo.save(&listing, test_ctx()).await.unwrap();

    let fetched = repo.find(&listing.id).await.unwrap().unwrap();
    assert_eq!(fetched.version, 2);
}

#[tokio::test]
async fn save_monthly_rent_with_deposit_and_rent() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-7", "owner7@example.com").await;
    let repo = PgListingRepository::new(pool);

    let now = Utc::now();
    let listing = Listing::try_new_draft(
        Id::new(),
        owner,
        Pnu::try_new("9999900101100070000").unwrap(),
        ListingType::Office,
        TransactionType::MonthlyRent,
        MoneyKrw::try_new(1_000_000).unwrap(),
        Some(MoneyKrw::try_new(50_000_000).unwrap()),
        Some(MoneyKrw::try_new(2_000_000).unwrap()),
        AreaM2::try_new(50.00).unwrap(),
        ListingTitle::try_new("월세 사무실").unwrap(),
        Description::try_new("").unwrap(),
        now,
    )
    .expect("listing");

    repo.save(&listing, test_ctx()).await.expect("save");
    let fetched = repo.find(&listing.id).await.unwrap().unwrap();
    assert_eq!(fetched.deposit, listing.deposit);
    assert_eq!(fetched.monthly_rent, listing.monthly_rent);
    assert_eq!(fetched.transaction_type, TransactionType::MonthlyRent);
}

// ---- SP5-iv: transactional audit_log + outbox_event 검증 ----

#[tokio::test]
async fn save_inserts_listing_audit_log_in_one_tx() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-aud-1", "audl1@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let listing = make_listing_sale(owner.clone());
    let ctx = MutationContext::new_user_action(owner, "corr-listing-aud-1", "create_listing");
    repo.save(&listing, ctx).await.expect("save");

    let audit_count: (i64,) = sqlx::query_as(
        "select count(*) from audit_log where resource_kind = 'listing' and resource_id = $1",
    )
    .bind(listing.id.as_str())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_count.0, 1);

    let outbox_count: (i64,) =
        sqlx::query_as("select count(*) from outbox_event where aggregate_kind = 'listing'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(outbox_count.0, 0);
}

#[tokio::test]
async fn save_listing_with_events_inserts_outbox_per_event() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-evt-1", "evtl1@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let listing = make_listing_sale(owner.clone());
    let event1: Arc<dyn DomainEvent> = Arc::new(TestEvent {
        event_type: "listing.draft_created",
        aggregate_id: listing.id.as_str().to_owned(),
        payload: serde_json::json!({"price_krw": listing.price.as_i64()}),
        occurred_at: Utc::now(),
    });
    let event2: Arc<dyn DomainEvent> = Arc::new(TestEvent {
        event_type: "listing.indexer_queued",
        aggregate_id: listing.id.as_str().to_owned(),
        payload: serde_json::json!({}),
        occurred_at: Utc::now(),
    });
    let ctx = MutationContext::new_user_action(owner, "corr-listing-evt-1", "create_listing")
        .with_events(vec![event1, event2]);
    repo.save(&listing, ctx).await.expect("save");

    let outbox_count: (i64,) = sqlx::query_as(
        "select count(*) from outbox_event \
         where aggregate_kind = 'listing' and aggregate_id = $1",
    )
    .bind(listing.id.as_str())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(outbox_count.0, 2);
}

#[tokio::test]
async fn save_listing_system_action_records_null_actor() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-listing-sys-1", "sysl1@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let listing = make_listing_sale(owner);
    let ctx = MutationContext::new_system_action("corr-listing-sys-1", "import");
    repo.save(&listing, ctx).await.expect("save");

    let null_actor_count: (i64,) = sqlx::query_as(
        "select count(*) from audit_log \
         where resource_kind = 'listing' and resource_id = $1 and actor_id is null",
    )
    .bind(listing.id.as_str())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(null_actor_count.0, 1);
}

// ---- SP6-iv: update_editable_fields + audit (broker 매물 등록) ----

#[tokio::test]
async fn update_editable_fields_round_trip_persists_new_values_and_bumps_version() {
    use listing_domain::entity::ListingUpdate;
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-sp6iv-1", "sp6iv1@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let mut listing = make_listing_sale(owner.clone());
    repo.save(&listing, test_ctx()).await.unwrap();

    // partial update — title + price.
    let update = ListingUpdate {
        title: Some(ListingTitle::try_new("수정된 제목").unwrap()),
        price: Some(MoneyKrw::try_new(700_000_000).unwrap()),
        ..Default::default()
    };
    listing.update_editable_fields(update, Utc::now()).unwrap();
    assert_eq!(listing.version, 2);

    let ctx = MutationContext::new_user_action(owner, "corr-sp6iv-update", "update_listing");
    repo.save(&listing, ctx).await.expect("save");

    let reloaded = repo.find(&listing.id).await.unwrap().expect("found");
    assert_eq!(reloaded.title.as_str(), "수정된 제목");
    assert_eq!(reloaded.price.as_i64(), 700_000_000);
    assert_eq!(reloaded.version, 2);
}

#[tokio::test]
async fn update_listing_records_update_listing_audit_action() {
    use listing_domain::entity::ListingUpdate;
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-sp6iv-2", "sp6iv2@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let mut listing = make_listing_sale(owner.clone());
    let create_ctx =
        MutationContext::new_user_action(owner.clone(), "corr-sp6iv-2-create", "create_listing");
    repo.save(&listing, create_ctx).await.unwrap();

    let update = ListingUpdate {
        title: Some(ListingTitle::try_new("새 제목").unwrap()),
        ..Default::default()
    };
    listing.update_editable_fields(update, Utc::now()).unwrap();
    let update_ctx =
        MutationContext::new_user_action(owner, "corr-sp6iv-2-update", "update_listing");
    repo.save(&listing, update_ctx).await.unwrap();

    // SP6-iv: 두 audit_log row — create_listing + update_listing.
    let audit_actions: Vec<(String,)> = sqlx::query_as(
        "select action from audit_log where resource_kind = 'listing' and resource_id = $1 \
         order by created_at",
    )
    .bind(listing.id.as_str())
    .fetch_all(&pool)
    .await
    .unwrap();

    assert_eq!(audit_actions.len(), 2);
    assert_eq!(audit_actions[0].0, "create_listing");
    assert_eq!(audit_actions[1].0, "update_listing");
}

#[tokio::test]
async fn submit_for_review_records_state_transition_audit() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-sp6iv-3", "sp6iv3@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let mut listing = make_listing_sale(owner.clone());
    repo.save(&listing, test_ctx()).await.unwrap();

    listing.submit_for_review(Utc::now()).unwrap();
    let ctx =
        MutationContext::new_user_action(owner.clone(), "corr-sp6iv-3-submit", "submit_for_review");
    repo.save(&listing, ctx).await.unwrap();

    let reloaded = repo.find(&listing.id).await.unwrap().unwrap();
    assert_eq!(reloaded.status, ListingStatus::PendingReview);
    assert_eq!(reloaded.version, 2);

    // submit_for_review action 기록.
    let submit_audit: Vec<(String,)> = sqlx::query_as(
        "select action from audit_log where resource_kind = 'listing' and resource_id = $1 \
         and action = 'submit_for_review'",
    )
    .bind(listing.id.as_str())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(submit_audit.len(), 1);
}

#[tokio::test]
async fn revise_after_rejection_returns_to_draft_with_audit() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-sp6iv-4", "sp6iv4@example.com").await;
    let repo = PgListingRepository::new(pool.clone());

    let mut listing = make_listing_sale(owner.clone());
    repo.save(&listing, test_ctx()).await.unwrap();

    listing.submit_for_review(Utc::now()).unwrap();
    repo.save(&listing, test_ctx()).await.unwrap();
    listing.reject(Utc::now()).unwrap();
    repo.save(&listing, test_ctx()).await.unwrap();
    assert_eq!(listing.status, ListingStatus::Rejected);

    listing.revise_after_rejection(Utc::now()).unwrap();
    let ctx = MutationContext::new_user_action(owner, "corr-sp6iv-4-revise", "revise_listing");
    repo.save(&listing, ctx).await.unwrap();

    let reloaded = repo.find(&listing.id).await.unwrap().unwrap();
    assert_eq!(reloaded.status, ListingStatus::Draft);

    let revise_audit: Vec<(String,)> = sqlx::query_as(
        "select action from audit_log where resource_kind = 'listing' and resource_id = $1 \
         and action = 'revise_listing'",
    )
    .bind(listing.id.as_str())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(revise_audit.len(), 1);
}

/// 적용된 마이그레이션의 단일 열 `CHECK (col IN (...))` 값 목록.
async fn check_values(pool: &sqlx::PgPool, table: &str, column: &str) -> Vec<String> {
    let defs: Vec<String> = sqlx::query_scalar(
        "select pg_get_constraintdef(c.oid) \
         from pg_constraint c \
         join pg_attribute a on a.attrelid = c.conrelid and a.attnum = c.conkey[1] \
         where c.conrelid = $1::regclass and c.contype = 'c' \
           and cardinality(c.conkey) = 1 and a.attname = $2",
    )
    .bind(table)
    .bind(column)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        defs.len(),
        1,
        "{table}.{column}: expected one CHECK, got {defs:?}"
    );
    // `'a'::character varying, 'b'::...` — 따옴표 사이(홀수 조각)가 값이에요.
    let mut values: Vec<String> = defs[0]
        .split('\'')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    values.sort();
    values
}

fn sorted(values: impl IntoIterator<Item = &'static str>) -> Vec<String> {
    let mut v: Vec<String> = values.into_iter().map(str::to_owned).collect();
    v.sort();
    v
}

/// Rust enum `ALL` 이 정본이에요. 한쪽에만 값을 더하면 여기서 실패해요.
#[tokio::test]
async fn db_check_constraints_match_shared_kernel_enums() {
    use shared_kernel::contact_visibility::ContactVisibility;

    let pool = setup_test_pool().await;
    let listing_types = sorted(ListingType::ALL.map(ListingType::as_str));
    let transaction_types = sorted(TransactionType::ALL.map(TransactionType::as_str));
    let statuses = sorted(ListingStatus::ALL.map(ListingStatus::as_str));
    let visibilities = sorted(ContactVisibility::ALL.map(ContactVisibility::as_str));

    for (table, column, expected) in [
        ("listing", "listing_type", &listing_types),
        ("listing", "transaction_type", &transaction_types),
        ("listing", "status", &statuses),
        ("listing", "contact_visibility", &visibilities),
        ("listing_marker_projection", "listing_type", &listing_types),
        (
            "listing_marker_projection",
            "transaction_type",
            &transaction_types,
        ),
        ("listing_marker_projection", "listing_status", &statuses),
    ] {
        assert_eq!(
            &check_values(&pool, table, column).await,
            expected,
            "{table}.{column} CHECK drifted from the shared-kernel enum"
        );
    }
}

/// SSOT 33: the amount CHECK accepts exactly what `TransactionType::requires_*` says. The applied
/// CHECK expression is evaluated against each case, so a migration that drifts fails here.
#[tokio::test]
async fn db_amount_check_matches_transaction_type_rule() {
    let pool = setup_test_pool().await;
    let definition: String = sqlx::query_scalar(
        "select pg_get_constraintdef(oid) from pg_constraint \
         where conname = 'listing_transaction_fields_chk'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let expression = definition
        .strip_prefix("CHECK ")
        .expect("a CHECK constraint");
    let query = format!(
        "select {expression} from (select $1::varchar as transaction_type, \
         $2::bigint as deposit_krw, $3::bigint as monthly_rent_krw) as listing"
    );
    for kind in TransactionType::ALL {
        for (deposit, rent) in [
            (None, None),
            (Some(1_i64), None),
            (None, Some(1_i64)),
            (Some(1), Some(1)),
        ] {
            let accepted: bool = sqlx::query_scalar(&query)
                .bind(kind.as_str())
                .bind(deposit)
                .bind(rent)
                .fetch_one(&pool)
                .await
                .unwrap();
            let expected = deposit.is_some() == kind.requires_deposit()
                && rent.is_some() == kind.requires_monthly_rent();
            assert_eq!(
                accepted, expected,
                "{kind} deposit={deposit:?} monthly_rent={rent:?}"
            );
        }
    }
}

/// Root ADR-0223: a parcel copy on a listing names the Foundation contract and snapshot it
/// came from, and the database refuses a copy that does not.
#[tokio::test]
async fn parcel_copy_records_its_foundation_source_and_an_unsourced_copy_is_refused() {
    use listing_domain::repository::ListingParcelDenormalize;
    use shared_kernel::admin_division::EupmyeondongCode;
    use shared_kernel::land_use_type::LandUseType;

    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-parcel-source", "parcel-source@example.com").await;
    let repo = PgListingRepository::new(pool.clone());
    let listing = make_listing_sale(owner);
    repo.save(&listing, test_ctx()).await.unwrap();

    let denormalize = ListingParcelDenormalize {
        admin_code: EupmyeondongCode::try_new("99999001").unwrap(),
        land_use_type: "공장용지".parse::<LandUseType>().expect("legal 지목"),
        zoning: None,
        source_contract: "foundation-platform.parcel_by_pnu_profile.v1".to_owned(),
        source_snapshot_id: "999990000000000002".to_owned(),
    };
    repo.update_parcel_denormalize(&listing.id, &denormalize)
        .await
        .unwrap();

    let (contract, snapshot): (Option<String>, Option<String>) = sqlx::query_as(
        "select parcel_source_contract, parcel_source_snapshot_id from listing where id = $1",
    )
    .bind(listing.id.as_str())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        contract.as_deref(),
        Some("foundation-platform.parcel_by_pnu_profile.v1")
    );
    assert_eq!(snapshot.as_deref(), Some("999990000000000002"));

    let unsourced =
        sqlx::query("update listing set parcel_source_snapshot_id = null where id = $1")
            .bind(listing.id.as_str())
            .execute(&pool)
            .await
            .expect_err("a parcel copy without its snapshot must be refused");
    let code = unsourced
        .as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .map(std::borrow::Cow::into_owned);
    assert_eq!(code.as_deref(), Some("23514"), "check_violation expected");
}

/// Root ADR-0223: a listing whose parcel copy was written before the migration (land use
/// set, no source) still saves after it. Postgres checks even a `NOT VALID` CHECK on
/// UPDATE, and save is `INSERT .. ON CONFLICT DO UPDATE`, so the migration must clear the
/// unsourced copies rather than leave them behind the constraint.
#[tokio::test]
async fn a_listing_copied_before_the_source_migration_still_saves() {
    // The migration's statements from this marker on act on rows that already exist.
    const MIGRATION: &str =
        include_str!("../../../migrations/20261014094000_listing_parcel_copy_names_its_source.sql");
    let tail = MIGRATION
        .split_once("-- Copies written before this migration.")
        .map(|(_, tail)| tail)
        .expect("migration names where its existing-row statements begin");

    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let owner = seed_owner(&pool, "zsub-parcel-legacy", "parcel-legacy@example.com").await;
    let repo = PgListingRepository::new(pool.clone());
    let mut listing = make_listing_sale(owner);
    repo.save(&listing, test_ctx()).await.unwrap();

    // The row as the old schema left it: a land-use copy with no source.
    sqlx::raw_sql("alter table listing drop constraint listing_parcel_copy_names_its_source_chk")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("update listing set parcel_land_use_type = '공장용지' where id = $1")
        .bind(listing.id.as_str())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(tail).execute(&pool).await.unwrap();

    listing.version = 2; // the next save of the same listing, as an edit would be
    repo.save(&listing, test_ctx())
        .await
        .expect("a listing copied before the migration must still save");
    let (land_use,): (Option<String>,) =
        sqlx::query_as("select parcel_land_use_type from listing where id = $1")
            .bind(listing.id.as_str())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(land_use, None, "the unsourced copy waits for the refresh");
}
