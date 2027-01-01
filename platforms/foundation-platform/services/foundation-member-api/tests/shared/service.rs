//! The whole service on a migrated store, asked by address as the product's API, staff and the listing service ask it.

use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, PoisonError,
};
use std::time::Duration;

use anyhow::Context as _;
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body, BodyDataStream},
    http::{header, Method, Request},
    Router,
};
use catalog_application::verify_real_estate_broker::VerifyRealEstateBroker;
use chrono::NaiveDate;
use foundation_disposable_database::{
    issuer::{issuer, named, role_token, token},
    login, TestResult,
};
use foundation_identity_token::IdentityTokenVerifier;
use foundation_member_api::{
    claim::decide::Decider,
    email::StoredEmails,
    erasure::{ErasureLedger, Record, Step},
    identity::VerifiedPerson,
    link::{Logins, ZitadelLogins},
    live::{pass::StoredPasses, Bell},
    nts::{Asked, BusinessRegistry, BusinessStatus, Registered},
    roster::PgRealEstateBrokerRoster,
    router, schema,
    sign_in::{SignIn, ZitadelDirectory},
    staff::StaffLooks,
    vault::{found_by, SealedAnswers, Vault},
    zitadel::Api,
    AppState, Queries, StoredMembers, GONGZZANG, LISTING,
};
use foundation_shared_kernel::{ContactId, MemberId};
use futures_util::StreamExt as _;
use serde_json::{json, Value};
use service_shell::{Identities, Services};
use sqlx::PgPool;
use tokio::time::timeout;
use tower::ServiceExt as _;
use uuid::Uuid;
use wiremock::MockServer;

use super::{MemoryPapers, NoReader};

pub const MEMBERS: &str = "member-project";
pub const STAFF: &str = "staff-project";
pub const ORGANIZATION: &str = "members-organization";
/// The audience of the tokens our services show this one.
pub const ITSELF: &str = "member-api";
/// The role the product's web runs as.
pub const GONGZZANG_ROLE: &str = "arn:aws:iam::000000000000:role/the-web";
/// The role the listing service runs as.
pub const LISTING_ROLE: &str = "arn:aws:iam::000000000000:role/the-listing-service";

/// A vault without KMS: a value sealed to its member, column and id (its bytes flipped, so the store never holds the
/// plaintext), which opens only for those.
pub struct TestVault;

pub fn sealed(member_id: MemberId, column: &str, id: Uuid, value: &str) -> Vec<u8> {
    let mut sealed = format!("{column}:{id}:{member_id}:").into_bytes();
    sealed.extend(value.bytes().map(|byte| !byte));
    sealed
}

#[async_trait]
impl Vault for TestVault {
    async fn seal(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        value: &str,
    ) -> anyhow::Result<Vec<u8>> {
        Ok(sealed(member_id, column, id, value))
    }
    async fn unseal(
        &self,
        member_id: MemberId,
        column: &str,
        id: Uuid,
        sealed: &[u8],
    ) -> anyhow::Result<String> {
        let to = format!("{column}:{id}:{member_id}:");
        let value = sealed
            .strip_prefix(to.as_bytes())
            .context("sealed to another member, column or id")?;
        Ok(String::from_utf8(value.iter().map(|byte| !byte).collect())?)
    }
    async fn lookup(&self, contact: &str) -> anyhow::Result<Vec<u8>> {
        Ok(format!("lookup:{}", found_by(contact)).into_bytes())
    }
    async fn proof(&self, said: &str) -> anyhow::Result<Vec<u8>> {
        Ok(format!("proof:{said}").into_bytes())
    }
    // 32 bytes, the stored hash's length, folded from what is hashed.
    async fn identity(&self, hashed: &str) -> anyhow::Result<Vec<u8>> {
        let mut hmac = [0_u8; 32];
        for (at, byte) in hashed.bytes().enumerate() {
            hmac[at % 32] ^= byte;
        }
        Ok(hmac.to_vec())
    }
}

/// A ledger no request here reaches.
struct NoLedger;

#[async_trait]
impl ErasureLedger for NoLedger {
    async fn newest(&self, _: MemberId) -> anyhow::Result<Option<Record>> {
        anyhow::bail!("nobody leaves here")
    }
    async fn append(&self, _: MemberId, _: u32, _: Step) -> anyhow::Result<()> {
        anyhow::bail!("nobody leaves here")
    }
}

/// The service's state on `pool`, its sign-in directory `zitadel`, and who it takes a token of `issuer`'s for.
pub fn parts(pool: PgPool, issuer: &str, zitadel: &str) -> TestResult<(AppState, Identities)> {
    let verifier = |issuer: &str, audience: &str| {
        IdentityTokenVerifier::new(
            issuer,
            audience,
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .map_err(|error| error.to_string())
    };
    let api = || {
        Api::new(
            zitadel.to_owned(),
            "id.example.invalid".into(),
            "synthetic".into(),
        )
    };
    let roster = Arc::new(PgRealEstateBrokerRoster::new(pool.clone()));
    let emails = Arc::new(StoredEmails {
        pool: pool.clone(),
        vault: Arc::new(TestVault),
    });
    let mut contract = schema()?;
    contract["x-member"]["claims"]["failures_per_day"] = 5.into();
    let queries = Arc::new(Queries::from_contract(&contract)?);
    let identities = Identities {
        member_tokens: Some(Arc::new(verifier(issuer, MEMBERS)?)),
        staff_tokens: Some(Arc::new(verifier(issuer, STAFF)?)),
        members: Some(Arc::new(StoredMembers(pool.clone()))),
        passes: Some(Arc::new(StoredPasses(pool.clone()))),
        services: Some(Arc::new(Services {
            tokens: Arc::new(verifier(issuer, ITSELF)?),
            roles: [
                (GONGZZANG.to_owned(), GONGZZANG_ROLE.to_owned()),
                (LISTING.to_owned(), LISTING_ROLE.to_owned()),
            ]
            .into(),
        })),
        looks: Some(Arc::new(StaffLooks::of(pool.clone()))),
        answers: Some(service_shell::Answers {
            store: Arc::new(pool.clone()),
            seal: Some(Arc::new(SealedAnswers(Arc::new(TestVault)))),
        }),
    };
    let records = Arc::new(pool.clone());
    let state = AppState {
        pool,
        queries,
        broker: VerifyRealEstateBroker::new(roster, None),
        identity: None,
        logins: Some(Arc::new(ZitadelLogins::new(api()?, ORGANIZATION.into()))),
        vault: Arc::new(TestVault),
        ledger: Arc::new(NoLedger),
        registry: None,
        standing: None,
        papers: Arc::new(super::papers(
            Arc::new(MemoryPapers::default()),
            Arc::new(NoReader),
        )),
        addresses: None,
        synthetic: Arc::default(),
        sign_in: Some(Arc::new(SignIn::new(
            Arc::new(ZitadelDirectory::new(api()?)),
            emails,
            records,
            Arc::new(TestVault),
            ORGANIZATION.into(),
            Vec::new(),
            Vec::new(),
        ))),
        hosted_sign_in: None,
        mailbox: None,
        live: Bell::default(),
    };
    Ok((state, identities))
}

/// A tax office without the tax office. It knows the numbers `99999000NN`, opened 2020-01-01 at an address of 예시시,
/// its 주업태 부동산업, and says of each what it was told to: 1 to 7 open but 2, suspended, and 3, closed, at first.
#[derive(Default)]
pub struct TaxOffice {
    /// The 대표 it has for every number.
    representatives: Mutex<Vec<String>>,
    /// What it says of a number now, in place of what it said at first; `None` does not answer.
    said: Mutex<Vec<(String, Option<Registered>)>>,
    /// The corporations' numbers it knows: the 대표 and the 법인등록번호 of each.
    corporations: Mutex<BTreeMap<String, (Vec<String>, String)>>,
    /// It takes longer to answer than anything else a claim waits for.
    pub slow: AtomicBool,
}

impl TaxOffice {
    pub fn of(representatives: &[&str]) -> Arc<Self> {
        let office = Self::default();
        office.represented_by(representatives);
        Arc::new(office)
    }

    pub fn represented_by(&self, names: &[&str]) {
        *self
            .representatives
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            names.iter().map(|name| (*name).to_owned()).collect();
    }

    /// It has `number`, open unless it says otherwise, as `corporation`'s, whose 대표 are `names` from now on.
    pub fn holds(&self, number: &str, corporation: &str, names: &[&str]) {
        let names = names.iter().map(|name| (*name).to_owned()).collect();
        self.corporations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(number.to_owned(), (names, corporation.to_owned()));
    }

    pub fn says(&self, number: &str, said: Option<Registered>) {
        self.said
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(0, (number.to_owned(), said));
    }

    fn stands(&self, number: &str) -> anyhow::Result<Registered> {
        let said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, said)) = said.iter().find(|(of, _)| of == number) {
            return said.context("no answer");
        }
        drop(said);
        let corporations = self
            .corporations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if corporations.contains_key(number) {
            return Ok(Registered::Open);
        }
        drop(corporations);
        Ok(match number.strip_prefix("99999000") {
            Some("01" | "04" | "05" | "06" | "07") => Registered::Open,
            Some("02") => Registered::Suspended,
            Some("03") => Registered::Closed,
            Some("08") => Registered::Merged,
            _ => Registered::NoMatch,
        })
    }
}

#[async_trait]
impl BusinessRegistry for TaxOffice {
    async fn validate(&self, asked: &Asked<'_>) -> anyhow::Result<Registered> {
        if self.slow.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let stands = self.stands(asked.business_no)?;
        let opened = NaiveDate::from_ymd_opt(2020, 1, 1).context("a date")?;
        let corporation = self
            .corporations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(asked.business_no)
            .cloned();
        let (names, its_number) = corporation.map_or_else(
            || {
                let names = self.representatives.lock();
                (names.unwrap_or_else(PoisonError::into_inner).clone(), true)
            },
            |(names, number)| {
                let its_number = asked.corp_no.is_empty() || asked.corp_no == number;
                (names, its_number)
            },
        );
        let matches = asked.start_date == opened
            && its_number
            && names.iter().any(|name| name == asked.name)
            && (asked.address.is_empty() || asked.address.starts_with("예시도 예시시"))
            && (asked.sector.is_empty() || asked.sector == "부동산업");
        Ok(if matches { stands } else { Registered::NoMatch })
    }
}

#[async_trait]
impl BusinessStatus for TaxOffice {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        self.stands(business_no)
    }
}

/// The service, and what it stands on.
pub struct Rig {
    /// The store, as its owner.
    pub admin: PgPool,
    pub state: AppState,
    pub papers: Arc<MemoryPapers>,
    pub app: Router,
    issuer: MockServer,
}

impl Rig {
    /// The service on `admin`'s store as its own role, `set` having changed what it is made of.
    pub async fn new(admin: PgPool, set: impl FnOnce(&mut AppState)) -> TestResult<Self> {
        let pool = login(&admin, "foundation_member").await?;
        Self::on(admin, pool, set).await
    }

    /// The service on `admin`'s store by the connections of `pool`, `set` having changed what it is made of.
    pub async fn on(
        admin: PgPool,
        pool: PgPool,
        set: impl FnOnce(&mut AppState),
    ) -> TestResult<Self> {
        let issuer = issuer().await;
        let (mut state, identities) = parts(pool, &issuer.uri(), &issuer.uri())?;
        let papers = Arc::new(MemoryPapers::default());
        state.papers = Arc::new(super::papers(papers.clone(), Arc::new(NoReader)));
        set(&mut state);
        let app = router(&state, identities)?;
        Ok(Self {
            admin,
            state,
            papers,
            app,
            issuer,
        })
    }

    /// The service with `office` for the tax office.
    pub async fn with(admin: PgPool, office: Arc<TaxOffice>) -> TestResult<Self> {
        Self::new(admin, |state| {
            state.registry = Some(office.clone());
            state.standing = Some(office);
        })
        .await
    }

    /// The token the product's web shows of its role.
    pub fn web(&self) -> TestResult<String> {
        role_token(&self.issuer.uri(), ITSELF, GONGZZANG_ROLE, 300)
    }

    /// The token the listing service shows of its role.
    pub fn listing_service(&self) -> TestResult<String> {
        role_token(&self.issuer.uri(), ITSELF, LISTING_ROLE, 300)
    }

    /// The token the member who signs in as `sub` holds.
    pub fn member(&self, sub: &str) -> TestResult<String> {
        token(&self.issuer.uri(), MEMBERS, sub, &[])
    }

    /// The token the staff member `sub` holds, who checks papers.
    pub fn staff(&self, sub: &str) -> TestResult<String> {
        self.staff_as(sub, "BrokerVerifier")
    }

    /// The token the staff member `sub` holds with `role`.
    pub fn staff_as(&self, sub: &str, role: &str) -> TestResult<String> {
        token(&self.issuer.uri(), STAFF, sub, &[role])
    }

    /// The token the agent `sub` holds, whom an administrator gave the name `staff_name`.
    pub fn agent(&self, sub: &str, staff_name: &str) -> TestResult<String> {
        named(
            &self.issuer.uri(),
            STAFF,
            sub,
            &["DealAgent"],
            Some(staff_name),
        )
    }

    pub async fn get(&self, who: &str, path: &str) -> TestResult<(u16, Value)> {
        ask(&self.app, Method::GET, path, who, None).await
    }

    pub async fn post(&self, who: &str, path: &str, body: Value) -> TestResult<(u16, Value)> {
        ask(&self.app, Method::POST, path, who, Some(body)).await
    }

    /// Decides every claim whose address is placed or whose office is on the roster now: how many.
    pub async fn decide(&self) -> TestResult<usize> {
        Ok(Decider::of(&self.state).pass().await?)
    }
}

/// A screen that is open: what rings it.
pub struct Screen {
    news: BodyDataStream,
    /// The `id` of what it last heard.
    pub heard_to: String,
}

impl Screen {
    /// The member who holds `token` opens their news with a pass, `back` the query of one who heard before.
    pub async fn of(rig: &Rig, token: &str, back: &str) -> TestResult<Self> {
        let (status, given) = rig.post(token, "/v1/me/stream-passes", json!({})).await?;
        assert_eq!(status, 200, "{given}");
        let pass = given["pass"].as_str().ok_or("no pass")?;
        Self::open(&rig.app, pass, &format!("/v1/stream{back}")).await
    }

    /// `token`'s holder opens the stream at `path`.
    pub async fn open(app: &Router, token: &str, path: &str) -> TestResult<Self> {
        let request = Request::get(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(Body::empty())?;
        let answer = app.clone().oneshot(request).await?;
        assert_eq!(answer.status().as_u16(), 200);
        assert_eq!(answer.headers()[header::CONTENT_TYPE], "text/event-stream");
        Ok(Self {
            news: answer.into_body().into_data_stream(),
            heard_to: String::new(),
        })
    }

    /// What rings it next, or none when nothing does within `wait`.
    pub async fn rung(&mut self, wait: Duration) -> TestResult<Option<String>> {
        match timeout(wait, self.news.next()).await {
            Err(_) => Ok(None),
            Ok(None) => Err("the stream ended".into()),
            Ok(Some(event)) => {
                let event = String::from_utf8(event?.to_vec())?;
                // That it is over, or that the other side writes, has none.
                let (event, id) = event
                    .split_once("id: ")
                    .unwrap_or_else(|| (event.trim_end(), ""));
                if !id.is_empty() {
                    id.trim().clone_into(&mut self.heard_to);
                }
                Ok(Some(event.to_owned()))
            }
        }
    }

    /// Whether `event` with `data` rings it next.
    pub async fn hears(&mut self, event: &str, data: &Value) -> TestResult {
        let rung = self.rung(Duration::from_secs(10)).await?;
        assert_eq!(rung, Some(format!("event: {event}\ndata: {data}\n")));
        Ok(())
    }

    /// That the other side writes in `conversation` rings it next.
    pub async fn typed(&mut self, conversation: &str) -> TestResult {
        let rung = self.rung(Duration::from_secs(10)).await?;
        let typing = json!({ "conversation_id": conversation });
        assert_eq!(rung, Some(format!("event: typing\ndata: {typing}")));
        Ok(())
    }

    /// The change of `conversation` rings it next, the screen of `who`, and holds what they read of it themselves.
    pub async fn reads(&mut self, rig: &Rig, who: &str, conversation: &str) -> TestResult {
        let rung = self.rung(Duration::from_secs(10)).await?.ok_or("nothing")?;
        let data =
            (rung.strip_prefix("event: conversation\ndata: ")).ok_or_else(|| rung.clone())?;
        let news: Value = serde_json::from_str(data)?;
        let of = format!("/v1/me/conversations/{conversation}");
        let now = json!({
            "conversation": rig.get(who, &of).await?.1,
            "messages": rig.get(who, &format!("{of}/messages?limit=3")).await?.1,
            "unread": rig.get(who, "/v1/me/notifications/unread").await?.1,
        });
        assert_eq!(news, json!({ "conversation_id": conversation, "now": now }));
        Ok(())
    }
}

/// The status and body `token`'s holder gets for `method` of `path`.
pub async fn ask(
    app: &Router,
    method: Method,
    path: &str,
    token: &str,
    body: Option<Value>,
) -> TestResult<(u16, Value)> {
    let body = body.map_or_else(Vec::new, |body| body.to_string().into_bytes());
    send(app, method, path, token, ("application/json", body)).await
}

/// The status and body `token`'s holder gets for `method` of `path` with a body of the type named, under a key of its own.
pub async fn send(
    app: &Router,
    method: Method,
    path: &str,
    token: &str,
    (media_type, body): (&str, Vec<u8>),
) -> TestResult<(u16, Value)> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(header::CONTENT_TYPE, media_type)
        .header("idempotency-key", Uuid::now_v7().to_string())
        .body(Body::from(body))?;
    let answer = app.clone().oneshot(request).await?;
    let status = answer.status().as_u16();
    let body = to_bytes(answer.into_body(), 1 << 20).await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// A synthetic member who may act and signs in as `sub`, their contact sealed as [`TestVault`] seals it: `name` theirs.
pub async fn member(pool: &PgPool, sub: &str, name: &str) -> TestResult<MemberId> {
    let member_id = unverified(pool, sub, name).await?;
    verified(pool, member_id, None).await?;
    Ok(member_id)
}

/// [`member`], but for the verification: one brought from the old service without it.
pub async fn unverified(pool: &PgPool, sub: &str, name: &str) -> TestResult<MemberId> {
    let (member_id, contact_id) = (MemberId::now_v7(), ContactId::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup) \
         VALUES ($1, 1, $2, $3, $4, $5, 'lookup:01000000000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .bind(sealed(member_id, "name", contact_id.as_uuid(), name))
    .bind(sealed(member_id, "email", contact_id.as_uuid(), "member@example.com"))
    .bind(sealed(member_id, "phone", contact_id.as_uuid(), "010-0000-0000"))
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id) VALUES ($1, 1, 'person', $2)",
    )
    .bind(member_id)
    .bind(contact_id)
    .execute(pool)
    .await?;
    Ok(member_id)
}

/// Ends `member_id`'s membership of the service: they left.
pub async fn left(pool: &PgPool, member_id: MemberId) -> TestResult {
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at) \
         SELECT member_id, version + 1, kind, contact_id, now() FROM member.member WHERE member_id = $1",
    )
    .bind(member_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// A sign-in directory no request here reaches.
pub struct NoLogins;

#[async_trait]
impl Logins for NoLogins {
    async fn move_to(&self, _: &str, _: &str) -> anyhow::Result<()> {
        anyhow::bail!("no sign-in moves here")
    }
}

/// The person whose CI is `ci`, as an agency gives them.
pub fn person(ci: &str, name: &str) -> VerifiedPerson {
    VerifiedPerson {
        agency: "synthetic",
        ci: ci.to_owned(),
        name: name.to_owned(),
        phone: Some("01000000000".to_owned()),
        given: format!(r#"{{"ci":"{ci}","name":"{name}"}}"#),
    }
}

/// The member's identity verification on record; `name` is theirs from it when it gave one.
pub async fn verified(pool: &PgPool, member_id: MemberId, name: Option<&str>) -> TestResult {
    verified_as(pool, member_id, &member_id.to_string(), name).await
}

/// [`verified`], of the person whose CI is `ci`.
pub async fn verified_as(
    pool: &PgPool,
    member_id: MemberId,
    ci: &str,
    name: Option<&str>,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at) VALUES ($1, $2, now()) \
         ON CONFLICT (member_id) DO UPDATE SET ci_hmac = excluded.ci_hmac",
    )
    .bind(member_id)
    .bind(TestVault.identity(ci).await?)
    .execute(pool)
    .await?;
    let Some(name) = name else { return Ok(()) };
    let contact_id: ContactId =
        sqlx::query_scalar("SELECT contact_id FROM member.member WHERE member_id = $1")
            .bind(member_id)
            .fetch_one(pool)
            .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, email_lookup, phone_lookup) \
         SELECT contact_id, version + 1, member_id, $2, email, phone, email_lookup, phone_lookup \
         FROM member.contact WHERE contact_id = $1",
    )
    .bind(contact_id)
    .bind(sealed(member_id, "name", contact_id.as_uuid(), name))
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.identity_record (record_id, member_id, agency, given) VALUES ($1, $2, 'synthetic', 'sealed')",
    )
    .bind(Uuid::now_v7())
    .bind(member_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The mark of a synthetic member of `kind`.
pub async fn marked(pool: &PgPool, member_id: MemberId, kind: &str) -> TestResult {
    sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, $2)")
        .bind(member_id)
        .bind(kind)
        .execute(pool)
        .await?;
    Ok(())
}

/// `method` of `path` with `body` as `who`, naming the version it changes and its own key.
pub async fn written(
    rig: &Rig,
    who: &str,
    (method, path, version, key): (Method, &str, Option<&str>, Option<Uuid>),
    body: &Value,
) -> TestResult<(u16, Value)> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {who}"))
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(version) = version {
        request = request.header(header::IF_MATCH, format!("\"{version}\""));
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
    }
    let request = request.body(Body::from(body.to_string()))?;
    let answer = rig.app.clone().oneshot(request).await?;
    let status = answer.status().as_u16();
    let body = to_bytes(answer.into_body(), 1 << 20).await?;
    Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

/// The status and the code of an answer.
pub fn code(answer: &(u16, Value)) -> (u16, &str) {
    (answer.0, answer.1["code"].as_str().unwrap_or_default())
}
