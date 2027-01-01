//! A write sent again is done once, whichever way the first one went.

use std::{collections::BTreeSet, sync::Arc};

use async_trait::async_trait;
use axum::{
    body::Body,
    extract::{FromRef, State},
    http::{header::LOCATION, Request, StatusCode},
    response::IntoResponse,
    Router,
};
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_identity_token::{IdentityTokenVerificationError, VerifiedMember};
use foundation_shared_kernel::{staff_address, MemberId};
use futures_util::future::join;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{
    commit, commit_so_far, once::Seal, request::met, routes, Answers, Api, Behind, Caller,
    Identities, Json, Limits, Problem, SignedIn, Tokens,
};
use sqlx::PgPool;
use tower::ServiceExt as _;
use uuid::Uuid;

const KEY: &str = "019b7000-0000-7000-8000-000000000001";
const ANOTHER: &str = "019b7000-0000-7000-8000-000000000002";

/// Everyone is who their token says.
struct TestTokens;

#[async_trait]
impl Tokens for TestTokens {
    async fn verify(&self, token: &str) -> Result<VerifiedMember, IdentityTokenVerificationError> {
        Ok(VerifiedMember {
            subject: token.to_owned(),
            roles: std::collections::BTreeSet::new(),
            staff_name: None,
        })
    }
}

const MEMBER: MemberId = MemberId::new(Uuid::from_u128(1));

/// The one member's key, which turns the bytes over; and opened it is seen.
struct TestSeal;

#[async_trait]
impl Seal for TestSeal {
    async fn seal(
        &self,
        members: &BTreeSet<MemberId>,
        id: Uuid,
        answer: String,
    ) -> anyhow::Result<Vec<u8>> {
        anyhow::ensure!(*members == BTreeSet::from([MEMBER]));
        let mut sealed = id.as_bytes().to_vec();
        sealed.extend(answer.bytes().map(|byte| !byte));
        Ok(sealed)
    }

    async fn open(
        &self,
        members: &BTreeSet<MemberId>,
        id: Uuid,
        sealed: Vec<u8>,
    ) -> anyhow::Result<String> {
        anyhow::ensure!(*members == BTreeSet::from([MEMBER]));
        met(MEMBER);
        let answer = sealed.strip_prefix(id.as_bytes());
        let answer = answer.ok_or_else(|| anyhow::anyhow!("sealed to another"))?;
        Ok(String::from_utf8(
            answer.iter().map(|byte| !byte).collect(),
        )?)
    }
}

#[derive(Clone)]
struct App(PgPool);

impl<D> FromRef<Behind<D, Self>> for App {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

/// How the work goes.
#[derive(Clone, Copy, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
enum Goes {
    Well,
    /// On record, and written in no transaction of the shell's.
    Beside,
    /// Something told, and nothing on record.
    Told,
    /// Done, and answered with a member's value.
    Shown,
    /// Not a thing done: a member's value is looked at, and that is on record.
    Looked,
    /// Refused, and that is on record.
    Counted,
    /// Refused as long as there is no work of it.
    Unready,
    /// Done, and its answer lost.
    Lost,
    /// Its first step is done, and the next fails.
    HalfWay,
}

#[derive(Deserialize, utoipa::ToSchema)]
struct Work {
    goes: Goes,
}

#[utoipa::path(post, path = "/v1/works", responses((status = 201)))]
async fn work(
    State(App(pool)): State<App>,
    caller: Caller<SignedIn>,
    Json(Work { goes }): Json<Work>,
) -> Result<impl IntoResponse, Problem> {
    let done = "INSERT INTO public.work (who) VALUES ($1) RETURNING number";
    let refused = || Problem::new(StatusCode::CONFLICT, "refused", "합성 거절");
    let number: i64 = if matches!(goes, Goes::Beside | Goes::Told) {
        sqlx::query_scalar(done)
            .bind(&caller.subject)
            .fetch_one(&pool)
            .await?
    } else {
        let mut tx = pool.begin().await?;
        let number = sqlx::query_scalar(done)
            .bind(&caller.subject)
            .fetch_one(&mut *tx)
            .await?;
        match goes {
            Goes::Unready => return Err(refused()),
            Goes::HalfWay | Goes::Looked => commit_so_far(tx).await?,
            _ => commit(tx).await?,
        }
        number
    };
    if matches!(goes, Goes::Shown | Goes::Looked) {
        met(MEMBER);
    }
    if goes == Goes::Beside {
        let _ = staff_address::noted(&json!({}));
    }
    match goes {
        Goes::Counted => Err(refused()),
        Goes::Lost | Goes::HalfWay => Err(anyhow::anyhow!("the synthetic loss").into()),
        _ => Ok((
            StatusCode::CREATED,
            [(LOCATION, format!("/v1/works/{number}"))],
            Json(json!({ "number": number, "who": caller.subject })),
        )),
    }
}

fn service(pool: &PgPool) -> anyhow::Result<Router> {
    let identities = Identities {
        member_tokens: Some(Arc::new(TestTokens)),
        answers: Some(Answers {
            store: Arc::new(pool.clone()),
            seal: Some(Arc::new(TestSeal)),
        }),
        ..Identities::default()
    };
    Api::new().route(SignedIn, routes!(work)).router(
        &App(pool.clone()),
        identities,
        Limits::default(),
    )
}

/// The status, the `Location` and the body of the answer to `who`, who sends `goes` with `key`.
async fn ask(
    service: &Router,
    who: &str,
    key: &str,
    goes: Goes,
) -> anyhow::Result<(u16, Option<String>, Value)> {
    let request = Request::post("/v1/works")
        .header("authorization", format!("Bearer {who}"))
        .header("content-type", "application/json")
        .header("idempotency-key", key)
        .body(Body::from(json!({ "goes": goes }).to_string()))?;
    let answer = service.clone().oneshot(request).await?;
    let location = answer.headers().get(LOCATION);
    let location = location
        .map(|to| to.to_str().map(str::to_owned))
        .transpose()?;
    let status = answer.status().as_u16();
    let body = axum::body::to_bytes(answer.into_body(), usize::MAX).await?;
    Ok((status, location, serde_json::from_slice(&body)?))
}

/// How much work there is by now.
async fn works(pool: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM public.work")
        .fetch_one(pool)
        .await
}

async fn with_a_table(pool: &PgPool) -> anyhow::Result<Router> {
    sqlx::query(
        "CREATE TABLE public.work (number bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, who text NOT NULL)",
    )
    .execute(pool)
    .await?;
    service(pool)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_write_sent_again_is_done_once_and_given_the_same_answer() -> TestResult {
    run_in_production_database("once_again", |pool| async move {
        let service = with_a_table(&pool).await?;
        // In the shell's commit, beside it, and refused on record.
        for (goes, status, key) in [
            (Goes::Well, 201, KEY),
            (Goes::Beside, 201, ANOTHER),
            (Goes::Counted, 409, "019b7000-0000-7000-8000-000000000003"),
            (Goes::Shown, 201, "019b7000-0000-7000-8000-000000000004"),
        ] {
            let before = works(&pool).await?;
            let first = ask(&service, "one", key, goes).await?;
            assert_eq!(first.0, status);
            assert_eq!(first.1.is_some(), status == 201);
            assert_eq!(ask(&service, "one", key, goes).await?, first);
            assert_eq!(
                ask(&service, "one", &format!("\"{key}\""), goes).await?,
                first
            );
            assert_eq!(works(&pool).await?, before + 1);
        }
        // What was only looked at is looked at again, and what was only told is told again.
        for (goes, key) in [
            (Goes::Looked, "019b7000-0000-7000-8000-000000000005"),
            (Goes::Told, "019b7000-0000-7000-8000-000000000006"),
        ] {
            let first = ask(&service, "one", key, goes).await?;
            assert_ne!(ask(&service, "one", key, goes).await?, first);
        }
        // The key is the caller's own.
        let theirs = ask(&service, "another", KEY, Goes::Well).await?;
        assert_eq!(theirs.2["who"], "another");
        // What the store holds says neither who nor what.
        let kept: Vec<Vec<u8>> = sqlx::query_scalar("SELECT answer FROM service.answered")
            .fetch_all(&pool)
            .await?;
        assert_eq!(kept.len(), 5);
        let says = |kept: &Vec<u8>| kept.windows(6).any(|part| part == b"number");
        assert!(!kept.iter().any(says));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn what_did_nothing_may_be_sent_again_and_what_lost_its_answer_says_so() -> TestResult {
    run_in_production_database("once_undone", |pool| async move {
        let service = with_a_table(&pool).await?;
        // Nothing done: nothing kept, whether it was refused or failed half way.
        for goes in [Goes::Unready, Goes::HalfWay] {
            let first = ask(&service, "one", KEY, goes).await?;
            assert_eq!(first.0, if goes == Goes::Unready { 409 } else { 500 });
            assert_eq!(first.2["code"] == "refused", goes == Goes::Unready);
        }
        assert_eq!(works(&pool).await?, 1);
        assert_eq!(ask(&service, "one", KEY, Goes::Well).await?.0, 201);
        // Another thing under the key that did one, and a key of no shape.
        let other = ask(&service, "one", KEY, Goes::Beside).await?;
        assert_eq!(
            (other.0, &other.2["code"]),
            (422, &json!("idempotency_key_reused"))
        );
        let none = ask(&service, "one", "synthetic", Goes::Well).await?;
        assert_eq!(
            (none.0, &none.2["code"]),
            (400, &json!("bad_idempotency_key"))
        );
        // Done, and no one was told how it went.
        assert_eq!(ask(&service, "one", ANOTHER, Goes::Lost).await?.0, 500);
        let again = ask(&service, "one", ANOTHER, Goes::Lost).await?;
        assert_eq!((again.0, &again.2["code"]), (409, &json!("already_done")));
        assert_eq!(works(&pool).await?, 3);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn of_two_sent_side_by_side_one_is_done_and_both_are_told_of_it() -> TestResult {
    run_in_production_database("once_beside", |pool| async move {
        let service = with_a_table(&pool).await?;
        let ask = || ask(&service, "one", KEY, Goes::Well);
        let (one, other) = join(ask(), ask()).await;
        let one = one?;
        assert_eq!(one.0, 201);
        assert_eq!(other?, one);
        assert_eq!(works(&pool).await?, 1);
        // One a day old is let go of with the next.
        sqlx::query("UPDATE service.answered SET asked_at = now() - interval '25 hours'")
            .execute(&pool)
            .await?;
        assert_eq!(
            self::ask(&service, "one", ANOTHER, Goes::Well).await?.0,
            201
        );
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM service.answered")
            .fetch_one(&pool)
            .await?;
        assert_eq!(kept, 1);
        Ok(())
    })
    .await
}
