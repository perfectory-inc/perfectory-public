//! Customers' mail to the inquiry address (`member_api.inquiry` of the AWS contract).
//!
//! SES keeps each mail as received in a private bucket, and that object is the only copy of what a person wrote: the
//! list and a read are made from it when staff look, nothing of it is in the store but that staff are done with it, and the
//! bucket's lifecycle deletes it once its retention ends (privacy-retention `dispute_record`). Staff read a mail as text,
//! never its HTML, and see an attachment's name and size alone.

use std::{collections::BTreeMap, sync::Arc};

use anyhow::{anyhow, Context};
use async_trait::async_trait;
use axum::extract::State;
use chrono::{DateTime, Utc};
use mail_parser::{Message, MessageParser};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use service_shell::{commit, Caller, Json, Path, Problem, Query, Staff};
use sqlx::{FromRow, PgExecutor, PgPool};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{audit, contract, erasure::s3_at, refusal::Reason, Answer, AppState};

/// How many mails a page of the list holds.
const PAGE: usize = 30;
/// What the list reads of a mail: its header fields are at its start.
const HEAD_BYTES: u64 = 64 * 1024;
/// The text shown of a mail, in characters.
const MAX_TEXT: usize = 200_000;
/// What stands before a place's id in a subject: the contract's `x-member.inquiry_mail.of_place`, as a test holds it.
const OF_PLACE: &str = "장소 번호";
/// The object SES writes to a rule's prefix when the rule is made; it is no mail.
const SETUP_OBJECT: &str = "AMAZON_SES_SETUP_NOTIFICATION";

/// A mail as kept, or the start of it.
#[derive(Clone)]
pub struct Mail {
    /// Its bytes, as many as were asked for.
    pub bytes: Vec<u8>,
    /// The whole mail's size.
    pub size: u64,
    /// When it came.
    pub at: DateTime<Utc>,
}

/// Where the mails are kept, each by the id SES gave it.
#[async_trait]
pub trait Mailbox: Send + Sync {
    /// Every mail kept: when it came and its id.
    async fn list(&self) -> anyhow::Result<Vec<(DateTime<Utc>, String)>>;
    /// The first `bytes` of the mail `id`, or `None`: no such mail, or its retention ended.
    async fn read(&self, id: &str, bytes: u64) -> anyhow::Result<Option<Mail>>;
}

/// The mails in S3 (`s3://<bucket>/<prefix>/`), with the task's credentials.
pub struct S3Mailbox {
    client: aws_sdk_s3::Client,
    bucket: String,
    prefix: String,
}

impl S3Mailbox {
    /// The mailbox at `url`.
    ///
    /// # Errors
    /// `url` is not an S3 prefix.
    pub async fn new(url: &str) -> anyhow::Result<Self> {
        let (client, bucket, prefix) = s3_at(url, "the inquiry mailbox").await?;
        Ok(Self {
            client,
            bucket,
            prefix,
        })
    }
}

/// The mailbox the settings name, if they do.
///
/// # Errors
/// `url` is not an S3 prefix.
pub async fn mailbox(url: Option<&str>) -> anyhow::Result<Option<Arc<dyn Mailbox>>> {
    Ok(match url {
        Some(url) => Some(Arc::new(S3Mailbox::new(url).await?)),
        None => None,
    })
}

/// When S3 wrote an object.
fn written(at: Option<&aws_sdk_s3::primitives::DateTime>) -> anyhow::Result<DateTime<Utc>> {
    at.and_then(|at| DateTime::from_timestamp(at.secs(), at.subsec_nanos()))
        .context("an inquiry mail without its time")
}

#[async_trait]
impl Mailbox for S3Mailbox {
    // shortcut: every list names every mail kept, 1,000 a call; keep their ids in a table once the reply needs one, or
    // past about 20,000 mails.
    async fn list(&self) -> anyhow::Result<Vec<(DateTime<Utc>, String)>> {
        let mut pages = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(&self.prefix)
            .into_paginator()
            .send();
        let mut mails = Vec::new();
        while let Some(page) = pages.next().await {
            for object in page.context("the inquiry mailbox")?.contents() {
                let id = object
                    .key()
                    .and_then(|key| key.strip_prefix(&self.prefix))
                    .unwrap_or_default();
                if is_mail(id) {
                    mails.push((written(object.last_modified())?, id.to_owned()));
                }
            }
        }
        Ok(mails)
    }

    async fn read(&self, id: &str, bytes: u64) -> anyhow::Result<Option<Mail>> {
        let object = match self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(format!("{}{id}", self.prefix))
            .range(format!("bytes=0-{}", bytes - 1))
            .send()
            .await
        {
            Ok(object) => object,
            Err(error)
                if error.as_service_error().is_some_and(
                    aws_sdk_s3::operation::get_object::GetObjectError::is_no_such_key,
                ) =>
            {
                return Ok(None)
            }
            Err(error) => return Err(anyhow::Error::new(error).context("an inquiry mail")),
        };
        // `bytes 0-65535/<the whole size>`.
        let size = object
            .content_range()
            .and_then(|range| range.rsplit('/').next()?.parse().ok())
            .context("an inquiry mail without its size")?;
        let at = written(object.last_modified())?;
        let bytes = object.body.collect().await.context("an inquiry mail")?;
        Ok(Some(Mail {
            bytes: bytes.to_vec(),
            size,
            at,
        }))
    }
}

/// Whether `id` can be a mail's.
fn is_mail(id: &str) -> bool {
    !id.is_empty() && !id.contains('/') && id != SETUP_OBJECT
}

/// The ids of the page after the mail `before` (the first when none), newest first and none of `left_out`, and whether
/// more follow.
fn page(
    mut mails: Vec<(DateTime<Utc>, String)>,
    before: Option<&str>,
    left_out: &BTreeMap<String, Ended>,
) -> (Vec<String>, bool) {
    mails.sort_unstable_by(|a, b| b.cmp(a));
    let from = before.map_or(0, |before| {
        mails
            .iter()
            .position(|(_, id)| id == before)
            // Mails go oldest first, so nothing is left after one that is gone.
            .map_or(mails.len(), |at| at + 1)
    });
    let mut ids: Vec<String> = mails
        .into_iter()
        .skip(from)
        .map(|(_, id)| id)
        .filter(|id| !left_out.contains_key(id))
        .take(PAGE + 1)
        .collect();
    let more = ids.len() > PAGE;
    ids.truncate(PAGE);
    (ids, more)
}

/// Who said that staff are done with a mail, and when.
#[derive(Debug, FromRow)]
struct Ended {
    staff_id: String,
    recorded_at: DateTime<Utc>,
}

/// The mails staff are done with, by id: `one` alone when it is given.
async fn ended(
    reads: impl PgExecutor<'_>,
    one: Option<&str>,
) -> sqlx::Result<BTreeMap<String, Ended>> {
    #[derive(FromRow)]
    struct Row {
        inquiry_id: String,
        #[sqlx(flatten)]
        ended: Ended,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT inquiry_id, staff_id, recorded_at FROM member.inquiry_ended \
         WHERE $1::text IS NULL OR inquiry_id = $1",
    )
    .bind(one)
    .fetch_all(reads)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.inquiry_id, row.ended))
        .collect())
}

/// What SES's scan said of a mail: `(spam, virus)`. SES writes its verdicts above the fields the sender wrote, so the
/// first of each is SES's. A mail is taken for infected unless SES says it is not.
fn verdicts(message: Option<&Message<'_>>) -> (bool, bool) {
    let verdict = |name: &str| {
        message
            .and_then(|message| message.headers().all(name).next())
            .map(|header| {
                String::from_utf8_lossy(header.raw_value())
                    .trim()
                    .to_ascii_uppercase()
            })
    };
    (
        verdict("X-SES-Spam-Verdict").as_deref() == Some("FAIL"),
        verdict("X-SES-Virus-Verdict").as_deref() != Some("PASS"),
    )
}

/// The place whose values a mail says are wrong: the id after the contract's words (`x-member.inquiry_mail.of_place`) in
/// its subject, as the product's screen begins such a mail.
fn place_of(subject: &str) -> Option<Uuid> {
    let (_, after) = subject.split_once(OF_PLACE)?;
    after.trim_start().get(..36)?.parse().ok()
}

/// The mail `id` as the list shows it (`StaffInquiry` without its text), `ended` when staff are done with it. One of more
/// than `most` bytes is not opened.
fn listed(
    id: &str,
    mail: &Mail,
    message: Option<&Message<'_>>,
    ended: Option<&Ended>,
    most: u64,
) -> Value {
    let from = message
        .and_then(Message::from)
        .and_then(|from| from.first());
    let subject = message.and_then(|message| message.subject());
    let (spam, virus) = verdicts(message);
    let blocked = if virus {
        Some("virus")
    } else if mail.size > most {
        Some("too_large")
    } else {
        None
    };
    json!({
        "inquiry_id": id, "received_at": mail.at, "size_bytes": mail.size, "spam": spam, "blocked": blocked,
        "from_name": from.and_then(|from| from.name()),
        "from_address": from.and_then(|from| from.address()),
        "subject": subject, "place_id": subject.and_then(place_of),
        "done_at": ended.map(|ended| ended.recorded_at),
        "done_by_staff_id": ended.map(|ended| &ended.staff_id),
    })
}

/// The mail `id` as a read shows it: `listed`, and its text and its attachments' names and sizes unless it is blocked.
/// A mail of HTML alone is read as its text.
fn opened(id: &str, mail: &Mail, ended: Option<&Ended>, most: u64) -> Value {
    let message = MessageParser::new().parse(&mail.bytes);
    let mut shown = listed(id, mail, message.as_ref(), ended, most);
    let open = message.filter(|_| shown["blocked"].is_null());
    shown["text"] = json!(open
        .as_ref()
        .and_then(|message| message.body_text(0))
        .map(|text| text.chars().take(MAX_TEXT).collect::<String>()));
    shown["attachments"] = open
        .iter()
        .flat_map(Message::attachments)
        .map(|part| json!({ "name": part.attachment_name(), "size_bytes": part.decoded_len() }))
        .collect();
    shown
}

/// The mails after `before`, newest first, a page (`StaffInquiryPage`); of all, or of those that wait for staff, one of
/// more than `most` bytes marked.
///
/// # Errors
/// The mailbox or the store cannot be read.
pub async fn inquiries(
    pool: &PgPool,
    mailbox: &dyn Mailbox,
    before: Option<&str>,
    show: Show,
    most: u64,
) -> anyhow::Result<Value> {
    let ended = ended(pool, None).await?;
    let none = BTreeMap::new();
    let left_out = if show == Show::Waiting { &ended } else { &none };
    let (ids, more) = page(mailbox.list().await?, before, left_out);
    let mails =
        futures_util::future::try_join_all(ids.iter().map(|id| mailbox.read(id, HEAD_BYTES)))
            .await?;
    let inquiries: Vec<Value> = ids
        .iter()
        .zip(&mails)
        .filter_map(|(id, mail)| {
            let mail = mail.as_ref()?;
            Some(listed(
                id,
                mail,
                MessageParser::new().parse(&mail.bytes).as_ref(),
                ended.get(id),
                most,
            ))
        })
        .collect();
    Ok(json!({ "inquiries": inquiries, "next_before": ids.last().filter(|_| more) }))
}

/// The mail `id` as staff read it (`StaffInquiry`), or `None`: no such mail, or its retention ended. One of more than
/// `most` bytes is not opened.
///
/// # Errors
/// The mailbox or the store cannot be read.
pub async fn inquiry(
    pool: &PgPool,
    mailbox: &dyn Mailbox,
    id: &str,
    most: u64,
) -> anyhow::Result<Option<Value>> {
    if !is_mail(id) {
        return Ok(None);
    }
    let Some(mail) = mailbox.read(id, most).await? else {
        return Ok(None);
    };
    let ended = ended(pool, Some(id)).await?;
    Ok(Some(opened(id, &mail, ended.get(id), most)))
}

/// Whether staff are done with a mail, as `staff` says now, or `None`: no such mail, or its retention ended. Said again
/// it changes nothing; a change is audited as `staff`'s.
///
/// # Errors
/// The mailbox cannot be read, or the store cannot be written.
pub async fn mark(
    pool: &PgPool,
    mailbox: &dyn Mailbox,
    staff: &str,
    id: &str,
    done: bool,
) -> anyhow::Result<Option<InquiryDone>> {
    if !is_mail(id) {
        return Ok(None);
    }
    let Some(mail) = mailbox.read(id, 1).await? else {
        return Ok(None);
    };
    let mut tx = pool.begin().await?;
    let changed = sqlx::query(
        "INSERT INTO member.inquiry_done (inquiry_id, received_at, done, staff_id) SELECT $1, $2, $3, $4 \
         WHERE $3 <> EXISTS (SELECT FROM member.inquiry_ended e WHERE e.inquiry_id = $1)",
    )
    .bind(id)
    .bind(mail.at)
    .bind(done)
    .bind(staff)
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 1 {
        let (by, after) = (format!("staff:{staff}"), json!({ "done": done }));
        audit(&mut tx, "inquiry.done", &by, id, &after).await?;
    }
    let ended = ended(&mut *tx, Some(id)).await?.remove(id);
    commit(tx).await?;
    let (done_at, done_by_staff_id) = ended
        .map(|ended| (ended.recorded_at, ended.staff_id))
        .unzip();
    Ok(Some(InquiryDone {
        done_at,
        done_by_staff_id,
    }))
}

/// The list's query.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
#[serde(deny_unknown_fields)]
pub struct Page {
    /// 앞 쪽의 마지막 메일(`next_before`).
    #[param(value_type = String, required = false)]
    before: Option<String>,
    /// `waiting` 은 끝내지 않은 것만. 없으면 `all`.
    #[param(inline)]
    show: Option<Show>,
}

/// 어느 메일을 보일지.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    /// 끝내지 않은 것만.
    Waiting,
    /// 전부.
    All,
}

/// 메일을 끝냈는지.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewInquiryDone {
    /// 끝냈으면 true, 끝낸 것을 되돌리면 false.
    pub done: bool,
}

/// 메일을 누가 언제 끝냈는지.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct InquiryDone {
    /// 끝냈다고 적은 때. 끝내지 않았으면 null.
    #[schema(required = true)]
    pub done_at: Option<DateTime<Utc>>,
    /// 끝냈다고 적은 직원의 id. 끝내지 않았으면 null.
    #[schema(required = true)]
    pub done_by_staff_id: Option<String>,
}

/// The customers' mailbox, once it is set up.
fn customers(state: &AppState) -> Result<&dyn Mailbox, Problem> {
    state
        .mailbox
        .as_deref()
        .ok_or_else(|| Problem::unavailable(anyhow!("no mailbox is set up")))
}

/// 고객이 문의 주소로 보낸 메일들, 새것부터 한 쪽. 보낸 사람과 제목은 버킷의 원문에서 그때 읽는다. 보관 기간이 지난 메일은 없다. 볼 때마다 감사 기록 하나를 쓴다.
#[utoipa::path(
    get,
    path = "/v1/staff/inquiries",
    operation_id = "staffInquiries",
    params(Page),
    responses(
        (status = 200, description = "메일 한 쪽.", body = contract::StaffInquiryPage),
    )
)]
pub(crate) async fn staff_list(
    State(state): State<AppState>,
    _: Caller<Staff>,
    Query(page): Query<Page>,
) -> Answer {
    let (mailbox, before) = (customers(&state)?, page.before.as_deref());
    let show = page.show.unwrap_or(Show::All);
    Ok(Json(
        inquiries(
            &state.pool,
            mailbox,
            before,
            show,
            state.queries.inquiry_max_bytes,
        )
        .await?,
    ))
}

/// 메일 하나: 글자만 보이고(HTML 은 글자로 바꾼다) 첨부는 이름과 크기만 보인다. 바이러스 검사를 통과하지 못했거나 너무 큰 메일은 내용을 싣지 않는다(blocked). 볼 때마다 감사 기록 하나를 쓴다.
#[utoipa::path(
    get,
    path = "/v1/staff/inquiries/{inquiry_id}",
    operation_id = "staffInquiry",
    params(("inquiry_id" = String, Path)),
    responses(
        (status = 200, description = "그 메일.", body = contract::StaffInquiry),
        (status = 404, description = "그런 메일이 없거나 보관 기간이 지났다."),
    )
)]
pub(crate) async fn staff_read(
    State(state): State<AppState>,
    _: Caller<Staff>,
    Path(inquiry_id): Path<String>,
) -> Answer {
    let mail = inquiry(
        &state.pool,
        customers(&state)?,
        &inquiry_id,
        state.queries.inquiry_max_bytes,
    )
    .await?;
    Ok(Json(mail.ok_or(Reason::NoSuchInquiry)?))
}

/// 직원이 메일을 끝냈다고 적거나 되돌린다. 끝낸 메일은 직원을 기다리는 수에서 빠진다. 같은 것을 다시 적으면 바뀌지 않는다.
#[utoipa::path(
    put,
    path = "/v1/staff/inquiries/{inquiry_id}/done",
    operation_id = "staffInquiryDone",
    params(("inquiry_id" = String, Path)),
    request_body = NewInquiryDone,
    responses(
        (status = 200, description = "지금 끝냈는지.", body = InquiryDone),
        (status = 404, description = "그런 메일이 없거나 보관 기간이 지났다(`no_such_inquiry`)."),
    )
)]
pub(crate) async fn staff_done(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(inquiry_id): Path<String>,
    Json(new): Json<NewInquiryDone>,
) -> Answer<Json<InquiryDone>> {
    let (mailbox, staff) = (customers(&state)?, &caller.staff_id);
    let marked = mark(&state.pool, mailbox, staff, &inquiry_id, new.done).await?;
    Ok(Json(marked.ok_or(Reason::NoSuchInquiry)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(bytes: &[u8], size: u64) -> Mail {
        Mail {
            bytes: bytes.to_vec(),
            size,
            at: DateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_page_goes_on_after_the_last_and_ends_with_the_oldest() {
        let at = |minute: i64| DateTime::UNIX_EPOCH + chrono::Duration::minutes(minute);
        let mails: Vec<_> = (0..31).map(|n| (at(n), format!("m{n}"))).collect();
        let none = BTreeMap::new();
        let (first, more) = page(mails.clone(), None, &none);
        assert_eq!((first.len(), first[0].as_str(), more), (PAGE, "m30", true));
        assert_eq!(
            page(mails.clone(), Some("m1"), &none),
            (vec!["m0".to_owned()], false)
        );
        assert_eq!(
            page(mails.clone(), Some("gone"), &none),
            (Vec::new(), false)
        );
        // Those left out make room for the older, and the page goes on after one that was left out since.
        let out = ["m30", "m1"].map(|id| {
            let ended = Ended {
                staff_id: "s".to_owned(),
                recorded_at: at(0),
            };
            (id.to_owned(), ended)
        });
        let out = BTreeMap::from(out);
        let (first, more) = page(mails.clone(), None, &out);
        assert_eq!((first.len(), first[0].as_str(), more), (29, "m29", false));
        assert_eq!(
            page(mails, Some("m1"), &out),
            (vec!["m0".to_owned()], false)
        );
        assert!(is_mail("abc123") && !is_mail(SETUP_OBJECT) && !is_mail("") && !is_mail("a/b"));
    }

    #[test]
    fn the_first_verdict_is_ses_s_and_a_mail_not_passed_or_too_large_is_not_opened() {
        let bad = b"X-SES-Spam-Verdict: FAIL\r\nX-SES-Virus-Verdict: FAIL\r\n\
            From: a@example.test\r\nX-SES-Virus-Verdict: PASS\r\nX-SES-Spam-Verdict: PASS\r\n\r\nhi\r\n";
        let shown = opened("m", &mail(bad, 9), None, 9);
        assert_eq!(
            (&shown["spam"], &shown["blocked"], &shown["text"]),
            (&json!(true), &json!("virus"), &Value::Null)
        );
        let good = b"X-SES-Spam-Verdict: GRAY\r\nX-SES-Virus-Verdict: PASS\r\n\r\nhi\r\n";
        let shown = opened("m", &mail(good, 9), None, 9);
        assert_eq!(
            (&shown["spam"], &shown["blocked"]),
            (&json!(false), &Value::Null)
        );
        assert_eq!(shown["text"].as_str().map(str::trim), Some("hi"));
        assert_eq!(
            opened("m", &mail(good, 10), None, 9)["blocked"],
            "too_large"
        );
        assert_eq!(
            opened("m", &mail(b"\r\nhi\r\n", 9), None, 9)["blocked"],
            "virus"
        );
    }

    #[test]
    fn a_subject_names_the_place_whose_values_are_wrong() -> anyhow::Result<()> {
        assert_eq!(
            crate::schema()?["x-member"]["inquiry_mail"]["of_place"],
            OF_PLACE
        );
        let place = "00000000-0000-4000-8000-000000000001";
        let named = |subject: String| place_of(&subject).map(|id| id.to_string());
        assert_eq!(
            named(format!("Re: 가상동 603 정보가 달라요 ({OF_PLACE} {place})")).as_deref(),
            Some(place)
        );
        assert_eq!(named(format!("내려간 매물 문의 ({place})")), None);
        assert_eq!(named(format!("{OF_PLACE} 가나다라")), None);
        Ok(())
    }

    #[test]
    fn a_mail_is_read_as_text_and_its_files_by_name() {
        // The subject and the text are EUC-KR, as old Korean mail clients write them ("문의").
        let raw = b"X-SES-Virus-Verdict: PASS\r\nFrom: =?EUC-KR?B?ua7Axw==?= <a@example.test>\r\nSubject: =?EUC-KR?B?ua7Axw==?=\r\n\
            MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n\
            --b\r\nContent-Type: text/html; charset=ks_c_5601-1987\r\nContent-Transfer-Encoding: base64\r\n\r\n\
            PHA+ua7AxzwvcD48c2NyaXB0PmFsZXJ0KDEpPC9zY3JpcHQ+\r\n\
            --b\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\n\
            Content-Transfer-Encoding: base64\r\n\r\nAAECAw==\r\n--b--\r\n";
        let shown = opened("m", &self::mail(raw, 9), None, 9);
        assert_eq!(shown["subject"], "문의");
        assert_eq!(shown["from_address"], "a@example.test");
        let text = shown["text"].as_str().unwrap_or_default();
        assert!(
            text.contains("문의") && !text.contains('<') && !text.contains("alert"),
            "{text}"
        );
        assert_eq!(
            shown["attachments"],
            json!([{ "name": "a.pdf", "size_bytes": 4 }])
        );
    }
}
