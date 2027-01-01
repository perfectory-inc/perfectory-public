//! What tells an open screen that a conversation of its reader's changed, and to a member's what it is now.
//!
//! The store says so as each change is committed (`member.ring_conversation`), never what was written. For each screen that
//! hears it the conversation is then read as its member reads it themselves, who they are now asked anew. Staff's reads are
//! recorded, so theirs is told that it changed alone. A ring lost or heard too often costs a read and shows nobody anything.

pub mod pass;

use std::{
    collections::{HashMap, VecDeque},
    convert::Infallible,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use anyhow::Context as _;
use axum::{
    extract::{Query, State},
    response::sse::{Event, Sse},
};
use chrono::{DateTime, TimeDelta, Utc};
use foundation_shared_kernel::{ConversationId, MemberId, OrganizationId};
use futures_util::{stream, Stream, StreamExt as _};
use serde::{Deserialize, Serialize};
use service_shell::{access::ActingMember, Caller, Deadline, Staff, Standing};
use sqlx::{postgres::PgListener, Executor as _, PgPool};
use tokio::{
    sync::broadcast,
    time::{timeout, Instant},
};
use utoipa::{IntoParams, ToSchema};

use crate::{
    conversation::{self, ConversationNow},
    me,
    refusal::Reason,
    Answer, AppState,
};

/// The channel `member.ring_conversation` rings.
const CHANNEL: &str = "member_conversation";
/// The channel that says which member signed out somewhere.
const SIGNED_OUT: &str = "member_signed_out";
/// The channel that says one side writes, to the other alone ([`crate::conversation::typing`]).
pub(crate) const TYPING: &str = "member_typing";
/// How long a stream lasts: the screen opens another, through its door, as whoever it then is.
const LASTS: Duration = Duration::from_secs(300);
/// How often a stream nothing happens on says it is there, so that nothing between closes it.
const SAYS_IT_IS_THERE: Duration = Duration::from_secs(15);
/// How long the store may say nothing before it is asked whether it is there, and may take to answer.
const QUIET: Duration = Duration::from_secs(60);
const ANSWERS: Duration = Duration::from_secs(10);
/// How long after the store was lost it is looked for again.
const LOOKS_AGAIN: Duration = Duration::from_secs(2);
/// How long the store may go unheard before someone is told.
const UNHEARD: Duration = Duration::from_mins(5);
/// How long what changed is kept for a screen that comes back. One away for longer reads everything.
const KEPT_FOR: TimeDelta = TimeDelta::minutes(6);
/// How long after a change was timed it may still be heard: its transaction commits after.
const HEARD_WITHIN: TimeDelta = TimeDelta::seconds(10);
/// How many screens members have open at once, and one person has; one more is answered `429` and reads every few seconds
/// instead. 500 took 90 MiB, so as many as this fill 512 MiB to where a second server has been asked for.
const OPEN_AT_ONCE: usize = 2000;
const OPEN_BY_ONE: usize = 20;
/// How many conversations a screen may have missed and be told of each. One that missed more reads everything.
const MISSED: usize = 10;
/// How many rings a slow screen may fall behind before it is told to read everything.
const BEHIND: usize = 256;

/// Whose conversation changed.
#[derive(Clone, Debug, Deserialize)]
struct Changed {
    conversation_id: ConversationId,
    rung_at: DateTime<Utc>,
    /// The sides that are members themselves.
    members: Vec<MemberId>,
    /// The sides that are every member of an organization.
    organizations: Vec<OrganizationId>,
    /// The organization whose staff read it.
    staff_of: Option<OrganizationId>,
    /// Set when a side read, and nothing else changed.
    #[serde(default)]
    read: Option<ReadUpTo>,
}

/// To where a side read.
#[derive(Clone, Copy, Debug, Deserialize)]
struct ReadUpTo {
    /// Whether it is the side whose staff read it.
    by_staff: bool,
    number: i32,
}

/// One ring.
#[derive(Clone, Debug)]
enum Rung {
    /// Of a conversation.
    Conversation(Changed),
    /// The other side writes in it now. Never said again: by then they may have stopped.
    Typing(Changed),
    /// This member signed out somewhere: their screens open again, each as whoever it then is.
    SignedOut(MemberId),
    /// Rings may have been lost.
    Everything,
}

/// Rings every screen that is open.
#[derive(Clone, Debug)]
pub struct Bell {
    rungs: broadcast::Sender<Rung>,
    lately: Arc<Mutex<Lately>>,
    /// How many screens each has open.
    open: Arc<Mutex<HashMap<Who, usize>>>,
}

/// What changed lately, in the order it was heard.
#[derive(Debug, Default)]
struct Lately {
    /// From when on every change is here; none until the store was first heard.
    from: Option<DateTime<Utc>>,
    /// Until when every change was heard. A screen is numbered by it and never by the clock: another server, which heard
    /// what this one did not, then knows what the screen missed here.
    heard_to: DateTime<Utc>,
    changes: VecDeque<Changed>,
}

impl Lately {
    fn keep(&mut self, changed: Changed, now: DateTime<Utc>) {
        while (self.changes.front()).is_some_and(|oldest| now - oldest.rung_at > KEPT_FOR) {
            self.changes.pop_front();
        }
        self.changes.push_back(changed);
    }

    /// The conversations `ear` may have missed a change of since `at`, each once; none when nobody knows them, of a moment
    /// too long ago, or when they are too many.
    fn missed(
        &self,
        ear: &Ear,
        at: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Option<VecDeque<Changed>> {
        let since = at.checked_sub_signed(HEARD_WITHIN)?;
        if since < self.from?.max(now - KEPT_FOR) {
            return None;
        }
        let mut missed: VecDeque<Changed> = VecDeque::new();
        for one in (self.changes.iter()).filter(|one| one.rung_at > since && ear.hears(one)) {
            let mut one = one.clone();
            let had = (missed.iter()).position(|had| had.conversation_id == one.conversation_id);
            if had.and_then(|nth| missed.remove(nth)).is_some() {
                // More than a reading, or more than one.
                one.read = None;
            }
            missed.push_back(one);
        }
        (missed.len() <= MISSED).then_some(missed)
    }
}

/// Whose screen it is.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Who {
    Member(MemberId),
    Staff(String),
}

impl Default for Bell {
    fn default() -> Self {
        Self {
            rungs: broadcast::Sender::new(BEHIND),
            lately: Arc::default(),
            open: Arc::default(),
        }
    }
}

impl Bell {
    fn lately(&self) -> MutexGuard<'_, Lately> {
        self.lately.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // No screen is open when it cannot be sent.
    fn ring(&self, rung: Rung) {
        // Kept before it is sent, so a screen that listens first and then asks what it missed misses none.
        if let Rung::Conversation(changed) = &rung {
            self.lately().keep(changed.clone(), Utc::now());
        }
        drop(self.rungs.send(rung));
    }

    /// Listens for a screen of `who`. However many members have open, staff open theirs.
    fn listen(&self, who: Who) -> Result<Listening, Reason> {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let theirs = open.get(&who).copied().unwrap_or_default();
        let full = matches!(who, Who::Member(_)) && open.values().sum::<usize>() >= OPEN_AT_ONCE;
        if full || theirs >= OPEN_BY_ONE {
            return Err(Reason::TooManyScreens);
        }
        open.insert(who.clone(), theirs + 1);
        drop(open);
        Ok(Listening {
            rungs: self.rungs.subscribe(),
            who,
            open: self.open.clone(),
        })
    }
}

/// A screen's hearing, counted while it is held.
struct Listening {
    rungs: broadcast::Receiver<Rung>,
    who: Who,
    open: Arc<Mutex<HashMap<Who, usize>>>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(theirs) = open.get_mut(&self.who) {
            *theirs -= 1;
            if *theirs == 0 {
                open.remove(&self.who);
            }
        }
    }
}

/// Rings `bell` for what the store says, while the service runs. It holds one connection of `pool`.
pub async fn follow_the_store(pool: PgPool, bell: Bell) {
    bell.lately().heard_to = Utc::now() - KEPT_FOR;
    let mut heard = Deadline::of("member.rings", UNHEARD);
    loop {
        let Err(error) = follow(&pool, &bell, &mut heard).await;
        heard.missed(&error);
        tokio::time::sleep(LOOKS_AGAIN).await;
    }
}

async fn follow(pool: &PgPool, bell: &Bell, heard: &mut Deadline) -> anyhow::Result<Infallible> {
    let mut store = PgListener::connect_with(pool).await?;
    store.listen_all([CHANNEL, SIGNED_OUT, TYPING]).await?;
    loop {
        // What changed while nobody heard: it listens again already, so none falls between.
        let from = bell.lately().heard_to - HEARD_WITHIN;
        let asked = Utc::now();
        let left: Vec<MemberId> = sqlx::query_scalar(
            "SELECT DISTINCT m.member_id FROM member.access_record a JOIN member.member m USING (zitadel_sub) \
             WHERE a.kind = 'logout' AND a.recorded_at > $1",
        )
        .bind(from)
        .fetch_all(&mut store)
        .await?;
        for member in left {
            bell.ring(Rung::SignedOut(member));
        }
        let unheard: Vec<String> = sqlx::query_scalar(
            "SELECT member.rung(c) FROM member.conversation c WHERE c.rung_at > $1 ORDER BY c.rung_at",
        )
        .bind(from)
        .fetch_all(&mut store)
        .await?;
        let first = bell.lately().from.is_none();
        for changed in unheard {
            let changed = serde_json::from_str(&changed)?;
            if first {
                bell.lately().changes.push_back(changed);
            } else {
                bell.ring(Rung::Conversation(changed));
            }
        }
        bell.lately().heard_to = asked;
        if first {
            bell.lately().from = Some(from);
            // Whoever opened a screen before was not heard for.
            bell.ring(Rung::Everything);
        }
        heard.done();
        // Until the connection was lost and made anew.
        while hear(&mut store, bell).await? {
            heard.done();
        }
    }
}

/// Waits for the next ring; whether the connection it came by is the same one still.
async fn hear(store: &mut PgListener, bell: &Bell) -> anyhow::Result<bool> {
    // Waiting for a ring loses none when it is given up (sqlx's `recv_unchecked`).
    match timeout(QUIET, store.try_recv()).await {
        Ok(Ok(Some(news))) if news.channel() == SIGNED_OUT => {
            bell.ring(Rung::SignedOut(news.payload().parse()?));
        }
        Ok(Ok(Some(news))) if news.channel() == TYPING => {
            bell.ring(Rung::Typing(serde_json::from_str(news.payload())?));
        }
        Ok(Ok(Some(news))) => {
            let changed: Changed = serde_json::from_str(news.payload())?;
            bell.lately().heard_to = changed.rung_at;
            bell.ring(Rung::Conversation(changed));
        }
        Ok(Ok(None)) => return Ok(false),
        Ok(Err(error)) => return Err(error.into()),
        Err(_) => {
            let asked = Utc::now();
            timeout(ANSWERS, store.execute("SELECT 1"))
                .await
                .context("the store does not answer")??;
            bell.lately().heard_to = asked;
        }
    }
    Ok(true)
}

/// Whose conversations a screen shows.
enum Ear {
    /// A member's own, and those of the organizations they are in.
    Member(ActingMember, Vec<OrganizationId>),
    /// The brokerage's that takes requests.
    Staff(Option<OrganizationId>),
}

impl Ear {
    fn is(&self, who: MemberId) -> bool {
        matches!(self, Self::Member(member, _) if member.member_id == who)
    }

    fn hears(&self, changed: &Changed) -> bool {
        match self {
            Self::Member(member, organizations) => {
                changed.members.contains(&member.member_id)
                    || changed
                        .organizations
                        .iter()
                        .any(|one| organizations.contains(one))
            }
            Self::Staff(brokerage) => brokerage.is_some() && changed.staff_of == *brokerage,
        }
    }
}

fn again() -> Event {
    Event::default().event("again").data("{}")
}

fn still() -> Event {
    Event::default().event("still").data("{}")
}

fn typing(conversation_id: ConversationId) -> Event {
    Event::default()
        .event("typing")
        .data(format!(r#"{{"conversation_id":"{conversation_id}"}}"#))
}

/// Whether whose ear it is may read `conversation_id` now.
async fn reads(state: &AppState, ear: &Ear, conversation_id: ConversationId) -> bool {
    let Ear::Member(member, _) = ear else {
        return true;
    };
    let asked = async {
        let known = me::known(&state.pool, &member.subject).await?;
        Ok(known.is_some_and(|known| known.standing != Standing::Left)
            && conversation::may_read(state, member.member_id, conversation_id).await?)
    };
    asked.await.unwrap_or_else(|error: sqlx::Error| {
        tracing::warn!(%error, "that one side writes is not told");
        false
    })
}

fn over() -> Event {
    Event::default().event("over").data("{}")
}

/// 신호 `conversation` 의 자료.
// No `Debug`: persons' words.
#[derive(Serialize, ToSchema)]
pub(crate) struct ConversationNews {
    /// 바뀐 대화.
    #[schema(value_type = uuid::Uuid)]
    conversation_id: ConversationId,
    /// 그 대화를 지금 읽은 것. 회원의 신호에만 있고, 읽지 못했으면 없다. 없으면 화면이 다시 읽는다.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false, nullable = false)]
    now: Option<ConversationNow>,
    /// 글은 그대로이고 한쪽이 읽은 곳만 바뀌었다. 직원의 신호에만 있다. 있으면 화면은 글을 다시 읽지 않는다.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false, nullable = false)]
    read: Option<ReadNews>,
}

/// 한쪽이 읽은 곳.
#[derive(Serialize, ToSchema)]
pub(crate) struct ReadNews {
    /// 중개법인 쪽이 읽었다. 아니면 상대가 읽었다.
    mine: bool,
    /// 여기까지 읽었다.
    number: i32,
}

/// What `ear` is told of the conversation that `changed`; none when whose it is left, and is told nothing more.
async fn of_one(state: &AppState, ear: &Ear, changed: &Changed) -> Option<Event> {
    let conversation_id = changed.conversation_id;
    let mut now = None;
    let mut read = None;
    if let Ear::Member(member, _) = ear {
        match me::known(&state.pool, &member.subject).await {
            Ok(Some(known)) if known.standing != Standing::Left => {
                let reader = (member.member_id, known.standing == Standing::Acting);
                now = (conversation::now(state, reader, conversation_id).await)
                    .inspect_err(|problem| tracing::warn!(?problem, "a change is told alone"))
                    .ok();
            }
            Ok(_) => return None,
            Err(error) => tracing::warn!(%error, "a change is told alone"),
        }
    } else {
        read = changed.read.map(|to| ReadNews {
            mine: to.by_staff,
            number: to.number,
        });
    }
    let news = ConversationNews {
        conversation_id,
        now,
        read,
    };
    (Event::default().event("conversation").json_data(news))
        .inspect_err(|error| tracing::error!(%error, "a change was not written"))
        .ok()
}

/// `event`, as what its screen heard to `at`: it says so when it comes back ([`Back`]).
fn numbered(event: Event, at: DateTime<Utc>) -> Event {
    event.id(at.timestamp_millis().to_string())
}

/// What a screen says of what it knows.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Back {
    /// 마지막으로 받은 신호의 `id`. 그 뒤로 바뀐 대화가 없으면 `still` 이, 있으면 그 대화들의 `conversation` 이 먼저 온다. 알 수 없거나 너무 많으면 `again` 이 온다.
    last_event_id: Option<String>,
    /// 아직 받은 신호가 없는 화면이 가진 것 가운데 가장 오래된 것을 읽은 지 몇 밀리초 지났나. 그때까지 들은 화면으로 친다.
    #[param(minimum = 0)]
    read_ms_ago: Option<u32>,
}

impl Back {
    /// Until when it knows what changed, unless what it says is no number of ours. How long ago is said and not when: its
    /// clock may be wrong.
    fn heard_to(&self) -> Option<DateTime<Utc>> {
        match &self.last_event_id {
            Some(id) => DateTime::from_timestamp_millis(id.parse().ok()?),
            None => Some(Utc::now() - TimeDelta::milliseconds(self.read_ms_ago?.into())),
        }
    }
}

/// What `ear` hears. First what the screen missed since `heard_to`: nothing, some conversations, or it reads everything.
///
/// One who left an organization since may be rung for its conversations until the stream ends ([`LASTS`]): that one they
/// knew changed, by its id alone. Every read asks who they are now.
fn heard(
    state: AppState,
    ear: Ear,
    listening: Listening,
    heard_to: Option<DateTime<Utc>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let (missed, heard) = {
        let lately = state.live.lately();
        let missed = heard_to.and_then(|at| lately.missed(&ear, at, Utc::now()));
        (missed, lately.heard_to)
    };
    let first = match &missed {
        None => Some(numbered(again(), heard)),
        Some(missed) if missed.is_empty() => Some(numbered(still(), heard)),
        // Numbered now, it would be lost if the stream broke before they were told.
        Some(_) => None,
    };
    let quiet = tokio::time::interval_at(Instant::now() + SAYS_IT_IS_THERE, SAYS_IT_IS_THERE);
    let news = stream::unfold(
        (state, ear, listening, quiet, missed.unwrap_or_default()),
        |(state, ear, mut listening, mut quiet, mut missed)| async move {
            loop {
                let rung = if let Some(changed) = missed.pop_front() {
                    Ok(Rung::Conversation(changed))
                } else {
                    tokio::select! {
                        // Told that it missed nothing only once nothing waits to be told.
                        biased;
                        rung = listening.rungs.recv() => rung,
                        _ = quiet.tick() => {
                            let event = numbered(still(), state.live.lately().heard_to);
                            return Some((event, (state, ear, listening, quiet, missed)));
                        }
                    }
                };
                let event = match rung {
                    Ok(Rung::Conversation(changed)) if ear.hears(&changed) => {
                        let told = Box::pin(of_one(&state, &ear, &changed)).await?;
                        numbered(told, changed.rung_at)
                    }
                    Ok(Rung::Typing(of)) if ear.hears(&of) => {
                        if !Box::pin(reads(&state, &ear, of.conversation_id)).await {
                            continue;
                        }
                        // Unnumbered: it is nothing to have missed.
                        typing(of.conversation_id)
                    }
                    Ok(Rung::SignedOut(who)) if ear.is(who) => return None,
                    Ok(Rung::Conversation(_) | Rung::Typing(_) | Rung::SignedOut(_)) => continue,
                    Ok(Rung::Everything) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        numbered(again(), state.live.lately().heard_to)
                    }
                    Err(broadcast::error::RecvError::Closed) => return None,
                };
                return Some((event, (state, ear, listening, quiet, missed)));
            }
        },
    );
    let events = stream::iter(first)
        .chain(news.take_until(Box::pin(tokio::time::sleep(LASTS))))
        .chain(stream::iter([over()]))
        // A server that is asked to stop waits for its answers to end.
        .take_until(Box::pin(foundation_shared_kernel::stop::stopped()))
        .map(Ok);
    Sse::new(events)
}

/// 중개법인의 대화가 바뀔 때마다 오는 신호(`text/event-stream`). 신호와 뜻은 회원의 것(`GET /v1/stream`)과 같다.
/// 다만 `conversation` 의 자료에 `now` 가 없고, 신호가 오면 화면이 그 대화를 다시 읽는다. 직원이 읽은 것은 기록에 남기 때문이다. `read` 가 있으면 글은 그대로라 다시 읽지 않는다. `typing` 도 회원의 것과 같다.
#[utoipa::path(
    get,
    path = "/v1/staff/stream",
    operation_id = "staffStream",
    params(Back),
    responses(
        (status = 200, description = "신호들.", body = String, content_type = "text/event-stream"),
        (status = 429, description = "이어진 화면이 너무 많거나 한 사람이 20개를 열었다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn staff(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Query(back): Query<Back>,
) -> Answer<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    let listening = state.live.listen(Who::Staff(caller.staff_id.clone()))?;
    let brokerage = sqlx::query_scalar("SELECT organization_id FROM member.deal_brokerage")
        .fetch_optional(&state.pool)
        .await?;
    Ok(heard(
        state,
        Ear::Staff(brokerage),
        listening,
        back.heard_to(),
    ))
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeDelta, Utc};
    use foundation_shared_kernel::{ConversationId, MemberId};
    use service_shell::access::ActingMember;
    use uuid::Uuid;

    use super::{
        Bell, Changed, Ear, Lately, ReadUpTo, Who, HEARD_WITHIN, KEPT_FOR, MISSED, OPEN_AT_ONCE,
        OPEN_BY_ONE,
    };

    #[test]
    fn a_screen_is_told_what_it_missed_and_reads_everything_only_when_nobody_knows() {
        let now = Utc::now();
        let one = MemberId::new(Uuid::from_u128(1));
        let member = ActingMember {
            member_id: one,
            subject: "one".to_owned(),
        };
        let ear = Ear::Member(member, Vec::new());
        let changed = |of: MemberId, ago: TimeDelta| Changed {
            conversation_id: ConversationId::new(Uuid::nil()),
            read: None,
            rung_at: now - ago,
            members: vec![of],
            organizations: Vec::new(),
            staff_of: None,
        };
        let (minute, second) = (TimeDelta::minutes(1), TimeDelta::seconds(1));
        let mut lately = Lately::default();
        let missed = |lately: &Lately, at| lately.missed(&ear, at, now).map(|missed| missed.len());
        // The store was not heard yet.
        assert_eq!(missed(&lately, now), None);

        lately.from = Some(now - minute * 3);
        lately.keep(changed(one, minute * 2), now);
        lately.keep(changed(MemberId::new(Uuid::from_u128(2)), second), now);
        assert_eq!(missed(&lately, now - minute), Some(0));
        assert_eq!(missed(&lately, now - minute * 2 - second), Some(1));
        // One timed a moment before may have been heard after.
        assert_eq!(
            missed(&lately, now - minute * 2 + HEARD_WITHIN / 2),
            Some(1)
        );
        // From before the store was heard, too long ago, and no moment there is.
        assert_eq!(missed(&lately, now - minute * 3), None);
        lately.from = Some(now - KEPT_FOR * 2);
        assert_eq!(missed(&lately, now - KEPT_FOR), None);
        assert_eq!(missed(&lately, DateTime::<Utc>::MIN_UTC), None);

        // Written in and then read, it is told of once, and as more than read.
        let mut read = changed(one, second);
        read.read = Some(ReadUpTo {
            by_staff: true,
            number: 1,
        });
        lately.keep(read.clone(), now);
        let only_read = |at| -> Vec<bool> {
            let missed = lately.missed(&ear, at, now).unwrap_or_default();
            missed.iter().map(|one| one.read.is_some()).collect()
        };
        assert_eq!(only_read(now), [true]);
        assert_eq!(only_read(now - minute * 2), [false]);
        for conversation in (1..)
            .map(Uuid::from_u128)
            .map(ConversationId::new)
            .take(MISSED)
        {
            read.conversation_id = conversation;
            lately.keep(read.clone(), now);
        }
        assert_eq!(missed(&lately, now), None, "too many to tell of each");

        // What is too old to be asked for is let go.
        lately.keep(changed(one, TimeDelta::zero()), now + KEPT_FOR + minute);
        assert_eq!(lately.changes.len(), 1);
    }

    #[test]
    fn one_person_keeps_no_one_else_from_opening_a_screen() {
        let bell = Bell::default();
        let one = Who::Member(MemberId::new(Uuid::from_u128(1)));
        let mut theirs: Vec<_> = (0..OPEN_BY_ONE)
            .filter_map(|_| bell.listen(one.clone()).ok())
            .collect();
        assert_eq!(theirs.len(), OPEN_BY_ONE);
        assert!(bell.listen(one.clone()).is_err());
        assert!(bell
            .listen(Who::Member(MemberId::new(Uuid::from_u128(2))))
            .is_ok());
        // One closed is one more to open.
        theirs.pop();
        assert!(bell.listen(one).is_ok());
    }

    #[test]
    fn staff_open_theirs_however_many_members_have_open() {
        let bell = Bell::default();
        let open: Vec<_> = (0..)
            .map(Uuid::from_u128)
            .map(MemberId::new)
            .map_while(|member| bell.listen(Who::Member(member)).ok())
            .collect();
        assert_eq!(open.len(), OPEN_AT_ONCE);
        assert!(bell.listen(Who::Staff("agent".to_owned())).is_ok());
        drop(open);
        assert!(bell.open.lock().is_ok_and(|open| open.is_empty()));
    }
}
