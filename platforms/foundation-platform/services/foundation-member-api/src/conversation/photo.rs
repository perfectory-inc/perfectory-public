//! The photos of a conversation: uploaded one by one, then sent together with a message, and seen by its two sides alone.
//!
//! What is uploaded is drawn again ([`crate::papers::open`]) in two sizes and not kept itself, so where and when it was
//! taken goes with it. The pictures are beside the members' papers, under who sent them, and pass through the service each
//! time: no address opens one by itself, and who may no longer read the conversation sees none.

use std::time::Duration;

use anyhow::Context as _;
use axum::{
    extract::State,
    http::{
        header::{CACHE_CONTROL, CONTENT_TYPE},
        HeaderName,
    },
};
use image::{imageops::FilterType, DynamicImage};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{
    Bytes, Caller, Json, Member, MemberEvenSuspended, Path, Problem, Query, Staff,
};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{shut, store, theirs, theirs_to_answer, Reader};
use crate::{
    contract,
    papers::{open, Area},
    refusal::Reason,
    staff::looked,
    Answer, AppState,
};

/// The most photos of a message.
pub const MOST_PHOTOS: usize = 30;
/// How many photos a member may upload in a day: far past what a person does by hand.
const UPLOADED_A_DAY: i64 = 1000;
/// The longer side of the small one: twice what a screen shows in the conversation.
const SMALL_SIDE: u32 = 800;
/// A small one never changes, so its reader's browser keeps it as long as they stay signed in, 12 hours. Each look at a large one is asked for: staff's are
/// on record.
const SMALL_KEPT: &str = "private, max-age=43200, immutable";
/// The file of a photo, as it is answered.
pub(super) type Picture = ([(HeaderName, &'static str); 2], Vec<u8>);
/// How long one may take to open.
const OPENS_WITHIN: Duration = Duration::from_secs(60);

/// 대화의 사진.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ConversationPhoto {
    /// 사진. 그림은 `GET …/photos/{photo_id}` 가 준다.
    pub photo_id: Uuid,
    /// 큰 그림의 가로 픽셀.
    pub width: i32,
    /// 큰 그림의 세로 픽셀.
    pub height: i32,
}

/// 어느 크기로 볼까.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PhotoSize {
    /// 대화 안에 늘어놓을 크기. 긴 쪽이 800픽셀까지.
    #[default]
    Small,
    /// 크게 볼 크기. 긴 쪽이 2400픽셀까지.
    Large,
}

impl PhotoSize {
    /// The file of `photo_id` in this size.
    fn name(self, photo_id: Uuid) -> String {
        let size = match self {
            Self::Small => "small",
            Self::Large => "large",
        };
        format!("{photo_id}/{size}.jpg")
    }
}

/// 어느 크기로 볼까.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct PhotoQuery {
    /// 없으면 `small`.
    #[serde(default)]
    #[param(inline, required = false)]
    pub(super) size: PhotoSize,
}

/// `large`, a picture we drew, as the small one.
fn small(large: &[u8]) -> anyhow::Result<Vec<u8>> {
    let page = open::pixels(large)?;
    if page.width().max(page.height()) <= SMALL_SIDE {
        return Ok(large.to_vec());
    }
    let page = DynamicImage::ImageRgb8(page).resize(SMALL_SIDE, SMALL_SIDE, FilterType::Triangle);
    open::jpeg(&page.into_rgb8())
}

/// Keeps `file` as a photo `writer` may send in `conversation_id`.
async fn keep(
    state: &AppState,
    writer: Reader<'_>,
    conversation_id: Uuid,
    file: &[u8],
) -> Answer<ConversationPhoto> {
    let mut reads = state.pool.acquire().await?;
    let row = theirs_to_answer(&mut reads, writer, conversation_id).await?;
    drop(reads);
    if matches!(writer, Reader::Staff(_)) && row.undisclosed {
        return Err(Reason::ConsentRequired.into());
    }
    if let Some(shut) = shut(row.state) {
        return Err(shut.into());
    }
    if file.is_empty() {
        return Err(Reason::PhotoEmpty.into());
    }
    if file.starts_with(b"%PDF-") {
        return Err(Reason::NotAPhoto.into());
    }
    let opened = state.papers.opener.open(file, 1, OPENS_WITHIN).await;
    let Some(page) = opened
        .map_err(Problem::unavailable)?
        .and_then(|opened| opened.pages.into_iter().next())
    else {
        return Err(Reason::NotAPhoto.into());
    };
    let large = page.kept;
    let (width, height) =
        foundation_media_originals::dimensions(&large).context("a photo has no size")?;
    let (large, small) = tokio::task::spawn_blocking(move || {
        let small = small(&large)?;
        anyhow::Ok((large, small))
    })
    .await
    .context("a photo was not made small")??;
    let photo = ConversationPhoto {
        photo_id: Uuid::now_v7(),
        width: i32::try_from(width).context("a photo past i32")?,
        height: i32::try_from(height).context("a photo past i32")?,
    };
    // Its row first, so a file whose upload broke off is found by it.
    if !add(&state.pool, conversation_id, writer, &photo).await? {
        return Err(Reason::TooManyUploads.into());
    }
    let owner = match writer {
        Reader::Member(member_id) => member_id,
        Reader::Staff(_) => row.seeker_member_id,
    };
    for (size, picture) in [(PhotoSize::Large, large), (PhotoSize::Small, small)] {
        state
            .papers
            .store
            .put(Area::Said, owner, &size.name(photo.photo_id), picture)
            .await
            .map_err(Problem::unavailable)?;
    }
    Ok(photo)
}

/// Adds the row of `photo`, sent with nothing yet; `false`, adding none, once a member uploaded as many as they may in a day.
async fn add(
    pool: &sqlx::PgPool,
    conversation_id: Uuid,
    writer: Reader<'_>,
    photo: &ConversationPhoto,
) -> sqlx::Result<bool> {
    let (member_id, staff_id) = store::apart(writer);
    let added = sqlx::query(
        "INSERT INTO member.conversation_photo (photo_id, conversation_id, member_id, staff_id, width, height) \
         SELECT $1, $2, $3, $4, $5, $6 WHERE (SELECT count(*) FROM member.conversation_photo \
             WHERE member_id = $3 AND recorded_at > now() - interval '1 day') < $7",
    )
    .bind(photo.photo_id)
    .bind(conversation_id)
    .bind(member_id)
    .bind(staff_id)
    .bind(photo.width)
    .bind(photo.height)
    .bind(UPLOADED_A_DAY)
    .execute(pool)
    .await?;
    Ok(added.rows_affected() == 1)
}

/// Says that `photo_ids`, which `writer` uploaded to `conversation_id`, were sent with the message `message_id`, in that
/// order.
///
/// # Errors
/// One of them is not theirs to send, was sent before, or is so old that it is about to go ([`crate::erasure`]).
pub(super) async fn sent(
    tx: &mut PgConnection,
    conversation_id: Uuid,
    writer: Reader<'_>,
    message_id: Uuid,
    photo_ids: &[Uuid],
) -> Answer<()> {
    if photo_ids.is_empty() {
        return Ok(());
    }
    let (member_id, staff_id) = store::apart(writer);
    let sent = sqlx::query(
        "UPDATE member.conversation_photo p SET message_id = $1, place = n.place \
         FROM unnest($2::uuid[]) WITH ORDINALITY AS n (photo_id, place) \
         WHERE p.photo_id = n.photo_id AND p.conversation_id = $3 AND p.message_id IS NULL \
           AND p.member_id IS NOT DISTINCT FROM $4 AND p.staff_id IS NOT DISTINCT FROM $5 \
           AND p.recorded_at > now() - interval '12 hours'",
    )
    .bind(message_id)
    .bind(photo_ids)
    .bind(conversation_id)
    .bind(member_id)
    .bind(staff_id)
    .execute(tx)
    .await?;
    if usize::try_from(sent.rows_affected()).context("a message's photos")? != photo_ids.len() {
        return Err(Reason::PhotoNotReady.into());
    }
    Ok(())
}

/// The photo `photo_id` of `conversation_id`, once sent, as `reader` sees it. Staff's look at a large one is on record, as
/// their reading of the messages with the small ones is.
async fn picture(
    state: &AppState,
    reader: Reader<'_>,
    (conversation_id, photo_id): (Uuid, Uuid),
    size: PhotoSize,
) -> Answer<Picture> {
    let mut reads = state.pool.acquire().await?;
    let row = theirs(&mut reads, reader, conversation_id).await?;
    if matches!(reader, Reader::Staff(_)) && row.undisclosed {
        return Err(Reason::ConsentRequired.into());
    }
    let owner: Option<Uuid> = sqlx::query_scalar(
        "SELECT coalesce(p.member_id, c.seeker_member_id) \
         FROM member.conversation_photo p JOIN member.conversation c USING (conversation_id) \
         JOIN member.conversation_message m ON m.message_id = p.message_id \
         WHERE p.photo_id = $1 AND p.conversation_id = $2 AND m.unsent_at IS NULL",
    )
    .bind(photo_id)
    .bind(conversation_id)
    .fetch_optional(&mut *reads)
    .await?;
    drop(reads);
    let picture = file(state, owner, photo_id, size).await?;
    if let (Reader::Staff(staff), PhotoSize::Large) = (reader, size) {
        looked(
            &state.pool,
            &staff.staff_id,
            "staff.conversation_read",
            &conversation_id.to_string(),
            &json!({ "member_id": owner, "photo_id": photo_id }),
        )
        .await?;
    }
    Ok(picture)
}

/// The file of the photo `photo_id`, under `owner`, when there is one for who asks.
pub(super) async fn file(
    state: &AppState,
    owner: Option<Uuid>,
    photo_id: Uuid,
    size: PhotoSize,
) -> Answer<Picture> {
    let owner = owner.ok_or(Reason::NoSuchPhoto)?;
    let picture = state
        .papers
        .store
        .get(Area::Said, owner, &size.name(photo_id))
        .await
        .map_err(Problem::unavailable)?
        .ok_or(Reason::NoSuchPhoto)?;
    let kept = match size {
        PhotoSize::Small => SMALL_KEPT,
        PhotoSize::Large => "private, no-store",
    };
    Ok((
        [(CONTENT_TYPE, "image/jpeg"), (CACHE_CONTROL, kept)],
        picture,
    ))
}

/// 보낼 사진 한 장을 올린다. 아직 아무에게도 보이지 않고, 글을 보낼 때 `photo_ids` 에 적으면 그 글에 붙는다. 여러 장이면 한 장씩 올린다. 12시간 안에 보내지 않으면 지워진다. 서버는 사진을 다시 그려 찍은 곳과 때를 지우고, 올린 파일은 두지 않는다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/photos",
    operation_id = "uploadConversationPhoto",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    request_body(content(
        (inline(contract::Photo) = "image/jpeg"),
        (inline(contract::Photo) = "image/png"),
        (inline(contract::Photo) = "image/webp"),
    )),
    responses(
        (status = 200, description = "올린 사진.", body = ConversationPhoto),
        (status = 403, description = "사무소의 중개보조원은 읽기만 한다(`brokers_only`)."),
        (status = 404, description = "나의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
        (status = 413, description = "10MB 를 넘는다."),
        (status = 422, description = "파일이 비었거나(`empty`), 사진으로 열리지 않는다(`not_a_photo`)."),
        (status = 429, description = "하루에 올릴 수 있는 1000장을 넘었다(`too_many_uploads`)."),
    )
)]
pub(crate) async fn upload(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path(conversation_id): Path<Uuid>,
    Bytes(file): Bytes,
) -> Answer<Json<ConversationPhoto>> {
    let writer = Reader::Member(caller.member_id);
    Ok(Json(keep(&state, writer, conversation_id, &file).await?))
}

/// 대화의 사진 한 장. 대화에 든 사람에게만, 보낸 뒤에만 나온다.
#[utoipa::path(
    get,
    path = "/v1/me/conversations/{conversation_id}/photos/{photo_id}",
    operation_id = "conversationPhoto",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("photo_id" = Uuid, Path, description = "사진."),
        PhotoQuery,
    ),
    responses(
        (status = 200, description = "그림.", body = inline(contract::Photo), content_type = "image/jpeg"),
        (status = 404, description = "나의 대화가 아니거나(`no_such_conversation`), 그 대화에서 보낸 사진이 아니다(`no_such_photo`)."),
    )
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Path(photo): Path<(Uuid, Uuid)>,
    Query(PhotoQuery { size }): Query<PhotoQuery>,
) -> Answer<Picture> {
    picture(&state, Reader::Member(caller.member_id), photo, size).await
}

/// 담당자가 보낼 사진 한 장을 올린다. 회원의 것과 같고, 하루에 올리는 수는 세지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversations/{conversation_id}/photos",
    operation_id = "staffUploadConversationPhoto",
    params(("conversation_id" = Uuid, Path, description = "대화.")),
    request_body(content(
        (inline(contract::Photo) = "image/jpeg"),
        (inline(contract::Photo) = "image/png"),
        (inline(contract::Photo) = "image/webp"),
    )),
    responses(
        (status = 200, description = "올린 사진.", body = ConversationPhoto),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니다(`no_such_conversation`)."),
        (status = 409, description = "대화가 닫혔거나(`conversation_closed`), 차단되었거나(`conversation_blocked`), 멈췄다(`conversation_paused`)."),
        (status = 413, description = "10MB 를 넘는다."),
        (status = 422, description = "파일이 비었거나(`empty`), 사진으로 열리지 않는다(`not_a_photo`)."),
    )
)]
pub(crate) async fn staff_upload(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(conversation_id): Path<Uuid>,
    Bytes(file): Bytes,
) -> Answer<Json<ConversationPhoto>> {
    let writer = Reader::Staff(&caller);
    Ok(Json(keep(&state, writer, conversation_id, &file).await?))
}

/// 중개법인의 대화의 사진 한 장. 큰 것을 볼 때마다 감사 기록이 남는다(작은 것은 글을 읽은 기록에 든다).
#[utoipa::path(
    get,
    path = "/v1/staff/conversations/{conversation_id}/photos/{photo_id}",
    operation_id = "staffConversationPhoto",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("photo_id" = Uuid, Path, description = "사진."),
        PhotoQuery,
    ),
    responses(
        (status = 200, description = "그림.", body = inline(contract::Photo), content_type = "image/jpeg"),
        (status = 403, description = "회원이 아직 다시 동의하지 않았거나 동의를 거두었다(`consent_required`)."),
        (status = 404, description = "중개법인의 대화가 아니거나(`no_such_conversation`), 그 대화에서 보낸 사진이 아니다(`no_such_photo`)."),
    )
)]
pub(crate) async fn staffs(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(photo): Path<(Uuid, Uuid)>,
    Query(PhotoQuery { size }): Query<PhotoQuery>,
) -> Answer<Picture> {
    picture(&state, Reader::Staff(&caller), photo, size).await
}
