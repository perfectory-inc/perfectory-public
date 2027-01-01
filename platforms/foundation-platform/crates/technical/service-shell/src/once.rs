//! A write sent again is done once: the door sees to it, for every `POST`, by its `Idempotency-Key`
//! (draft-ietf-httpapi-idempotency-key-header).
//!
//! The caller makes a UUID for each thing it asks, and sends it again when no answer came. That the thing was done is a
//! row written in the transaction that did it ([`commit`]), so the one is never there without the other, and of two sent
//! side by side the later is undone and given the earlier one's answer. A request that did nothing leaves no row, and
//! may be sent again under its key; one whose act on record another crate wrote has its row a moment after.
//!
//! A person's `POST` without a key is refused: a page that forgets it would look right until an answer is lost.
//!
//! A row names no one: its id is a hash of who asked, where, and the key, and the answer is sealed with another such
//! hash, which only the request sent again brings. One that shows a member's values is sealed with their own key too
//! ([`Seal`]), so it opens no more once they are erased, and opened again it is seen again. It is gone after a day.

use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::{anyhow, Context as _};
use async_trait::async_trait;
use aws_lc_rs::{
    aead::{Aad, Nonce, RandomizedNonceKey, AES_256_GCM, NONCE_LEN},
    digest::{digest, SHA256},
};
use axum::{
    body::{to_bytes, Body},
    extract::{FromRequest as _, Request},
    http::{
        header::{CONTENT_LENGTH, CONTENT_TYPE},
        response, HeaderMap, HeaderName, Method, StatusCode,
    },
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use foundation_shared_kernel::{staff_address, MemberId};
use sqlx::{PgPool, Postgres, Transaction};
use utoipa::openapi::{
    path::{Operation, ParameterBuilder, ParameterIn},
    schema::Type,
    KnownFormat, ObjectBuilder, Required, SchemaFormat,
};
use uuid::Uuid;

use crate::{
    problem::{Bytes, Problem},
    request::those_met,
};

const HEADER: HeaderName = HeaderName::from_static("idempotency-key");

/// How often, and how long apart, the answer of a request that was done is looked for: it is written a moment after.
const LOOKS: u32 = 20;
const APART: Duration = Duration::from_millis(100);

tokio::task_local! {
    static ONCE: Arc<Once>;
}

/// Where a service keeps the answers it gave.
#[derive(Clone)]
pub struct Answers {
    /// Its store.
    pub store: Arc<dyn Kept>,
    /// Its members' keys; none where no route opens what is sealed with them.
    pub seal: Option<Arc<dyn Seal>>,
}

/// What a request said, and its sealed answer once there is one.
pub type Row = (Vec<u8>, Option<Vec<u8>>);

/// The rows of the answers given.
#[async_trait]
pub trait Kept: Send + Sync {
    /// The row of the request `id`; none when it was not done.
    ///
    /// # Errors
    /// The store does not answer.
    async fn row(&self, id: &[u8]) -> sqlx::Result<Option<Row>>;

    /// Keeps `answer` beside the row its work wrote, or in a row of its own when an act on record was in no [`commit`];
    /// and lets go of a few that are a day old.
    ///
    /// # Errors
    /// The store does not take it.
    async fn keep(&self, id: &[u8], request: &[u8], answer: &[u8]) -> sqlx::Result<()>;
}

#[async_trait]
impl Kept for PgPool {
    async fn row(&self, id: &[u8]) -> sqlx::Result<Option<Row>> {
        sqlx::query_as("SELECT request, answer FROM service.answered WHERE id = $1")
            .bind(id)
            .fetch_optional(self)
            .await
    }

    async fn keep(&self, id: &[u8], request: &[u8], answer: &[u8]) -> sqlx::Result<()> {
        sqlx::query(
            "WITH past AS (DELETE FROM service.answered WHERE id IN (SELECT id FROM service.answered \
                 WHERE asked_at < now() - interval '1 day' ORDER BY asked_at LIMIT 10 FOR UPDATE)) \
             INSERT INTO service.answered AS a (id, request, answer) VALUES ($1, $2, $3) \
             ON CONFLICT (id) DO UPDATE SET answer = EXCLUDED.answer WHERE a.answer IS NULL",
        )
        .bind(id)
        .bind(request)
        .bind(answer)
        .execute(self)
        .await?;
        Ok(())
    }
}

/// Seals an answer with the keys of the members whose values it shows.
#[async_trait]
pub trait Seal: Send + Sync {
    /// `answer`, of the request `id`, sealed with the key of each of `members`.
    ///
    /// # Errors
    /// A key is gone, or cannot be asked for.
    async fn seal(
        &self,
        members: &BTreeSet<MemberId>,
        id: Uuid,
        answer: String,
    ) -> anyhow::Result<Vec<u8>>;

    /// The answer [`seal`](Self::seal) sealed; the request being answered then [`met`](crate::request::met) `members`.
    ///
    /// # Errors
    /// As [`seal`](Self::seal), or it is not theirs.
    async fn open(
        &self,
        members: &BTreeSet<MemberId>,
        id: Uuid,
        sealed: Vec<u8>,
    ) -> anyhow::Result<String>;
}

/// The request being answered, as its row says it.
struct Once {
    id: Vec<u8>,
    request: Vec<u8>,
    done: AtomicBool,
}

impl Once {
    /// What its answer is sealed to.
    fn named(&self) -> anyhow::Result<Uuid> {
        let id = self.id.get(..16).context("a request's hash")?;
        Ok(Uuid::from_slice(id)?)
    }
}

/// Commits `tx`, which did what the request being answered asks, or what a program does.
///
/// # Errors
/// The store refuses it, or the same request, sent beside this one, was done first: `tx` is undone, and the door gives
/// that one's answer over whatever the handler makes of this error.
pub async fn commit(mut tx: Transaction<'_, Postgres>) -> sqlx::Result<()> {
    let once = ONCE.try_with(Arc::clone).ok();
    let Some(once) = once.filter(|once| !once.done.load(Ordering::Relaxed)) else {
        return tx.commit().await;
    };
    let first = sqlx::query(
        "INSERT INTO service.answered (id, request) VALUES ($1, $2) ON CONFLICT DO NOTHING",
    )
    .bind(&once.id)
    .bind(&once.request)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if first == 0 {
        tx.rollback().await?;
        return Err(sqlx::Error::Protocol(
            "the same request was done beside this one".to_owned(),
        ));
    }
    tx.commit().await?;
    once.done.store(true, Ordering::Relaxed);
    Ok(())
}

/// Commits `tx`, which did not yet do what the request asks: a count, a note that something was read, a place kept for
/// what comes next. Sent again, the request does it again.
///
/// # Errors
/// The store refuses it.
pub async fn commit_so_far(tx: Transaction<'_, Postgres>) -> sqlx::Result<()> {
    tx.commit().await
}

/// Says in `operation`, a `POST`, that it takes the key, or `needs` it; one that reads it has said so itself.
pub(crate) fn describe(operation: &mut Operation, needs: bool) {
    let given = operation.parameters.get_or_insert_with(Vec::new);
    if given
        .iter()
        .any(|given| given.name.eq_ignore_ascii_case(HEADER.as_str()))
    {
        return;
    }
    given.push(
        ParameterBuilder::new()
            .name("Idempotency-Key")
            .parameter_in(ParameterIn::Header)
            .required(if needs {
                Required::True
            } else {
                Required::False
            })
            .description(Some(
                "보내는 쪽이 요청마다 만든 UUID. 답을 받지 못해 같은 값으로 다시 보내면 한 번만 하고 처음의 답을 준다. \
                 하루 동안 기억한다.",
            ))
            .schema(Some(
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .format(Some(SchemaFormat::KnownFormat(KnownFormat::Uuid))),
            ))
            .build(),
    );
}

/// The answer of `next` to `request` of `who`, or the one it was given before; a refusal when it `needs` a key and brings
/// none. Only a `POST` is looked at: the other methods say of themselves that twice is once.
pub(crate) async fn answered(
    who: Option<&str>,
    needs: bool,
    answers: Option<&Answers>,
    request: Request,
    next: Next,
) -> Response {
    if request.method() != Method::POST || !(needs || request.headers().contains_key(&HEADER)) {
        return next.run(request).await;
    }
    keyed(who.unwrap_or_default(), answers, request, next)
        .await
        .unwrap_or_else(Problem::into_response)
}

async fn keyed(
    who: &str,
    answers: Option<&Answers>,
    request: Request,
    next: Next,
) -> Result<Response, Problem> {
    let answers =
        answers.ok_or_else(|| Problem::internal("a write with nowhere to keep its answer"))?;
    let (parts, body) = request.into_parts();
    let key = parts.headers.get(&HEADER).and_then(|key| {
        // The draft writes the value in quotes.
        Uuid::try_parse(key.to_str().ok()?.trim_matches('"')).ok()
    });
    let key = key.ok_or_else(|| {
        Problem::new(
            StatusCode::BAD_REQUEST,
            "bad_idempotency_key",
            "Idempotency-Key 에 UUID 를 보내 주세요.",
        )
    })?;
    let (body, says) = if is_file(&parts.headers) {
        let said = [CONTENT_TYPE, CONTENT_LENGTH].map(|name| parts.headers.get(name));
        let said = said.map(|value| value.map_or(&b""[..], |value| value.as_bytes()));
        (body, hash(&said))
    } else {
        let whole = Request::from_parts(parts.clone(), body);
        let Bytes(whole) = Bytes::from_request(whole, &()).await?;
        let says = hash(&[&whole]);
        (Body::from(whole), says)
    };
    let of = |what: &[u8]| {
        let to = parts.uri.to_string();
        hash(&[what, who.as_bytes(), to.as_bytes(), key.as_bytes()])
    };
    let secret = of(b"answer");
    let once = Arc::new(Once {
        id: of(b"row"),
        request: says,
        done: AtomicBool::new(false),
    });

    if let Some(answer) = given(answers, &once, &secret).await? {
        return Ok(answer);
    }
    let answer = next.run(Request::from_parts(parts, body));
    let answer = ONCE.scope(once.clone(), answer).await;
    let met = those_met();
    if !once.done.load(Ordering::Relaxed) {
        if !answer.status().is_success() {
            // It may be refused for what the same request, sent beside it, did meanwhile.
            return Ok(given(answers, &once, &secret).await?.unwrap_or(answer));
        }
        if !met.is_empty() || !staff_address::wrote() {
            // It did nothing, or only looked: sent again it looks again, if it still may.
            return Ok(answer);
        }
    }
    if answer.status().is_server_error() {
        return Ok(answer);
    }
    let (head, body) = answer.into_parts();
    let body = to_bytes(body, usize::MAX)
        .await
        .context("an answer that ends")?;
    // It is done: the caller is told so, whatever becomes of the row.
    if let Err(error) = keep(answers, &once, &secret, (met, &head, &body)).await {
        tracing::warn!(error = format!("{error:#}"), "an answer is not kept");
    }
    Ok(Response::from_parts(head, Body::from(body)))
}

/// Whether the body is a photo or a paper: only the route knows how large one may be, so it is told by its kind and its
/// size.
fn is_file(headers: &HeaderMap) -> bool {
    headers
        .get(CONTENT_TYPE)
        .is_some_and(|kind| !kind.as_bytes().starts_with(b"application/json"))
}

/// The answer the request was given before, or `None` when it was not done.
async fn given(answers: &Answers, once: &Once, secret: &[u8]) -> Result<Option<Response>, Problem> {
    for _ in 0..LOOKS {
        match answers.store.row(&once.id).await? {
            None => return Ok(None),
            Some((request, _)) if request != once.request => {
                return Err(Problem::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "idempotency_key_reused",
                    "같은 Idempotency-Key 로 다른 내용을 보냈습니다.",
                ))
            }
            Some((_, Some(sealed))) => match opened(answers, once, secret, sealed).await {
                Ok(answer) => return Ok(Some(answer)),
                // A member it shows is erased since.
                Err(error) => {
                    tracing::warn!(error = format!("{error:#}"), "a kept answer opens no more");
                    break;
                }
            },
            Some((_, None)) => tokio::time::sleep(APART).await,
        }
    }
    // Its answer was lost with the copy that did it, or opens no more.
    Err(Problem::new(
        StatusCode::CONFLICT,
        "already_done",
        "이미 처리한 요청입니다. 새로 고쳐서 확인해 주세요.",
    ))
}

/// Seals the answer and has it kept.
async fn keep(
    answers: &Answers,
    once: &Once,
    secret: &[u8],
    (met, head, body): (BTreeSet<MemberId>, &response::Parts, &[u8]),
) -> anyhow::Result<()> {
    let body = if met.is_empty() {
        body.to_vec()
    } else {
        let seal = answers.seal.as_ref().context("no members' keys")?;
        let said = std::str::from_utf8(body)?.to_owned();
        seal.seal(&met, once.named()?, said).await?
    };
    let answer = sealed(secret, met, head, &body)?;
    answers.store.keep(&once.id, &once.request, &answer).await?;
    Ok(())
}

/// One hash of `parts`, each told from the next.
fn hash(parts: &[&[u8]]) -> Vec<u8> {
    let each = parts
        .iter()
        .flat_map(|part| digest(&SHA256, part).as_ref().to_vec());
    digest(&SHA256, &each.collect::<Vec<_>>()).as_ref().to_vec()
}

fn cipher(secret: &[u8]) -> anyhow::Result<RandomizedNonceKey> {
    RandomizedNonceKey::new(&AES_256_GCM, secret).map_err(|_| anyhow!("an answer's key"))
}

/// The answer sealed: the nonce, then whom it shows, its status and its headers on a line, and its body after it.
fn sealed(
    secret: &[u8],
    met: BTreeSet<MemberId>,
    head: &response::Parts,
    body: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let headers = head.headers.iter();
    let headers: Vec<(&str, &str)> = headers
        .filter_map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)))
        .collect();
    let mut text = serde_json::to_vec(&(met, head.status.as_u16(), headers))?;
    text.push(b'\n');
    text.extend_from_slice(body);
    let nonce = cipher(secret)?
        .seal_in_place_append_tag(Aad::empty(), &mut text)
        .map_err(|_| anyhow!("an answer did not seal"))?;
    Ok([&nonce.as_ref()[..], &text[..]].concat())
}

async fn opened(
    answers: &Answers,
    once: &Once,
    secret: &[u8],
    mut kept: Vec<u8>,
) -> anyhow::Result<Response> {
    let unread = || anyhow!("a kept answer does not open");
    let (nonce, text) = kept.split_at_mut_checked(NONCE_LEN).ok_or_else(unread)?;
    let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| unread())?;
    let text = cipher(secret)?
        .open_in_place(nonce, Aad::empty(), text)
        .map_err(|_| unread())?;
    let line = text.iter().position(|&byte| byte == b'\n');
    let (head, body) = text.split_at(line.ok_or_else(unread)? + 1);
    let (met, status, headers): (BTreeSet<MemberId>, u16, Vec<(String, String)>) =
        serde_json::from_slice(head)?;
    let mut body = body.to_vec();
    if !met.is_empty() {
        let seal = answers.seal.as_ref().context("no members' keys")?;
        body = seal.open(&met, once.named()?, body).await?.into_bytes();
    }
    let mut answer = Response::builder().status(status);
    for (name, value) in headers {
        answer = answer.header(name, value);
    }
    Ok(answer.body(Body::from(body))?)
}
