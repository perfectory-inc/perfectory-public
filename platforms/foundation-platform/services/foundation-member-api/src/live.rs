//! What tells an open screen to read again: that a conversation of its reader's changed, never what was written in it.
//!
//! The store says so as each change is committed (`member.ring_conversation`). Every read stays behind its own door, so a
//! ring lost or heard too often costs a read and shows nobody anything.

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
use futures_util::{stream, Stream, StreamExt as _};
use serde::Deserialize;
use service_shell::{Caller, MemberEvenSuspended, Staff};
use sqlx::{postgres::PgListener, Executor as _, PgPool};
use tokio::{
    sync::broadcast,
    time::{timeout, Instant},
};
use utoipa::IntoParams;
use uuid::Uuid;

use crate::{refusal::Reason, Answer, AppState};

/// The channel `member.ring_conversation` rings.
const CHANNEL: &str = "member_conversation";
/// How long a stream lasts: the screen opens another, through its door, as whoever it then is.
const LASTS: Duration = Duration::from_secs(300);
/// How often a stream nothing happens on says it is there, so that nothing between closes it.
const SAYS_IT_IS_THERE: Duration = Duration::from_secs(15);
/// How long the store may say nothing before it is asked whether it is there, and may take to answer.
const QUIET: Duration = Duration::from_secs(60);
const ANSWERS: Duration = Duration::from_secs(10);
/// How long after the store was lost it is looked for again.
const LOOKS_AGAIN: Duration = Duration::from_secs(2);
/// How long what changed is kept for a screen that comes back. One away for longer reads everything.
const KEPT_FOR: TimeDelta = TimeDelta::minutes(6);
/// How long after a change was timed it may still be heard: its transaction commits after.
const HEARD_WITHIN: TimeDelta = TimeDelta::seconds(10);
/// How many screens members have open at once, and one person has; one more is answered `429` and reads every few seconds
/// instead. 2000 took 34 MiB and a file each (a quarter of a CPU, axum 0.8.9).
const OPEN_AT_ONCE: usize = 2000;
const OPEN_BY_ONE: usize = 20;
/// How many rings a slow screen may fall behind before it is told to read everything.
const BEHIND: usize = 256;

/// Whose conversation changed.
#[derive(Clone, Debug, Deserialize)]
struct Changed {
    conversation_id: Uuid,
    rung_at: DateTime<Utc>,
    /// The sides that are members themselves.
    members: Vec<Uuid>,
    /// The sides that are every member of an organization.
    organizations: Vec<Uuid>,
    /// The organization whose staff read it.
    staff_of: Option<Uuid>,
}

/// One ring.
#[derive(Clone, Debug)]
enum Rung {
    /// Of a conversation.
    Conversation(Changed),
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
    changes: VecDeque<Changed>,
}

impl Lately {
    fn keep(&mut self, changed: Changed, now: DateTime<Utc>) {
        while (self.changes.front()).is_some_and(|oldest| now - oldest.rung_at > KEPT_FOR) {
            self.changes.pop_front();
        }
        self.changes.push_back(changed);
    }

    /// Whether `ear` may have missed a change since `at`, which nobody knows of a moment too long ago.
    fn missed(&self, ear: &Ear, at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        let Some((since, from)) = at.checked_sub_signed(HEARD_WITHIN).zip(self.from) else {
            return true;
        };
        since < from.max(now - KEPT_FOR)
            || (self.changes.iter()).any(|one| one.rung_at > since && ear.hears(one))
    }
}

/// Whose screen it is.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Who {
    Member(Uuid),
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
    let mut heard_to = Utc::now() - KEPT_FOR;
    loop {
        let Err(error) = follow(&pool, &bell, &mut heard_to).await;
        tracing::warn!(%error, "the store's rings are not heard");
        tokio::time::sleep(LOOKS_AGAIN).await;
    }
}

/// `heard_to` is until when every change was heard.
async fn follow(
    pool: &PgPool,
    bell: &Bell,
    heard_to: &mut DateTime<Utc>,
) -> anyhow::Result<Infallible> {
    let mut store = PgListener::connect_with(pool).await?;
    store.listen(CHANNEL).await?;
    loop {
        // What changed while nobody heard: it listens again already, so none falls between.
        let from = *heard_to - HEARD_WITHIN;
        let asked = Utc::now();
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
        if first {
            bell.lately().from = Some(from);
            // Whoever opened a screen before was not heard for.
            bell.ring(Rung::Everything);
        }
        *heard_to = asked;
        // Until the connection was lost and made anew.
        while hear(&mut store, bell, heard_to).await? {}
    }
}

/// Waits for the next ring; whether the connection it came by is the same one still.
async fn hear(
    store: &mut PgListener,
    bell: &Bell,
    heard_to: &mut DateTime<Utc>,
) -> anyhow::Result<bool> {
    // Waiting for a ring loses none when it is given up (sqlx's `recv_unchecked`).
    match timeout(QUIET, store.try_recv()).await {
        Ok(Ok(Some(news))) => {
            let changed: Changed = serde_json::from_str(news.payload())?;
            *heard_to = changed.rung_at;
            bell.ring(Rung::Conversation(changed));
        }
        Ok(Ok(None)) => return Ok(false),
        Ok(Err(error)) => return Err(error.into()),
        Err(_) => {
            let asked = Utc::now();
            timeout(ANSWERS, store.execute("SELECT 1"))
                .await
                .context("the store does not answer")??;
            *heard_to = asked;
        }
    }
    Ok(true)
}

/// Whose conversations a screen shows.
enum Ear {
    /// A member's own, and those of the organizations they are in.
    Member(Uuid, Vec<Uuid>),
    /// The brokerage's that takes requests.
    Staff(Option<Uuid>),
}

impl Ear {
    fn hears(&self, changed: &Changed) -> bool {
        match self {
            Self::Member(member_id, organizations) => {
                changed.members.contains(member_id)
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

fn over() -> Event {
    Event::default().event("over").data("{}")
}

fn of_one(changed: &Changed) -> Event {
    Event::default().event("conversation").data(format!(
        "{{\"conversation_id\":\"{}\"}}",
        changed.conversation_id
    ))
}

/// `event`, as what its screen heard to `at`: it says so when it comes back ([`Back`]).
fn numbered(event: Event, at: DateTime<Utc>) -> Event {
    event.id(at.timestamp_millis().to_string())
}

/// What a screen that was heard before says.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Back {
    /// 마지막으로 받은 신호의 `id`. 그 뒤로 바뀐 대화가 없으면 `again` 대신 `still` 이 먼저 온다.
    last_event_id: Option<String>,
}

impl Back {
    /// Until when it heard, unless what it says is no number of ours.
    fn heard_to(&self) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp_millis(self.last_event_id.as_ref()?.parse().ok()?)
    }
}

/// What `ear` hears. First whether the screen reads everything: it does unless it heard to `heard_to` and nothing of its
/// reader's changed since.
///
/// One who left an organization since may be rung for its conversations until the stream ends ([`LASTS`]): that one they
/// knew changed, by its id alone. Every read asks who they are now.
fn heard(
    bell: &Bell,
    ear: Ear,
    listening: Listening,
    heard_to: Option<DateTime<Utc>>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let now = Utc::now();
    let missed = heard_to.is_none_or(|at| bell.lately().missed(&ear, at, now));
    let first = numbered(if missed { again() } else { still() }, now);
    let quiet = tokio::time::interval_at(Instant::now() + SAYS_IT_IS_THERE, SAYS_IT_IS_THERE);
    let news = stream::unfold(
        (ear, listening, quiet),
        |(ear, mut listening, mut quiet)| async move {
            loop {
                let rung = tokio::select! {
                    // Told that it missed nothing only once nothing waits to be told.
                    biased;
                    rung = listening.rungs.recv() => rung,
                    _ = quiet.tick() => {
                        return Some((numbered(still(), Utc::now()), (ear, listening, quiet)));
                    }
                };
                let event = match rung {
                    Ok(Rung::Conversation(changed)) if ear.hears(&changed) => {
                        numbered(of_one(&changed), changed.rung_at)
                    }
                    Ok(Rung::Conversation(_)) => continue,
                    Ok(Rung::Everything) | Err(broadcast::error::RecvError::Lagged(_)) => {
                        numbered(again(), Utc::now())
                    }
                    Err(broadcast::error::RecvError::Closed) => return None,
                };
                return Some((event, (ear, listening, quiet)));
            }
        },
    );
    let events = stream::iter([first])
        .chain(news.take_until(Box::pin(tokio::time::sleep(LASTS))))
        .chain(stream::iter([over()]))
        // A server that is asked to stop waits for its answers to end.
        .take_until(Box::pin(foundation_shared_kernel::stop::stopped()))
        .map(Ok);
    Sse::new(events)
}

/// 나의 대화가 바뀔 때마다 오는 신호(`text/event-stream`). 글은 싣지 않는다. 신호가 오면 화면이 그 대화를 다시 읽는다.
///
/// `conversation`: 새 글, 읽음, 닫기, 차단처럼 한 대화가 바뀌었다. 자료는 `{"conversation_id"}`. `again`: 놓친 신호가 있을 수
/// 있으니 목록과 연 대화를 다시 읽는다. `still`: 여기까지 놓친 것이 없다. 이을 때마다 `again` 이나 `still` 하나가 먼저 오고,
/// 그 뒤로 `still` 이 15초마다 온다. 5분마다 `over` 가 오고 서버가 끊는다. 화면은 바로 다시 잇는다. `over` 없이 끊기면 여러
/// 화면이 함께 끊긴 것일 수 있으니 저마다 다른 때에 잇는다.
#[utoipa::path(
    get,
    path = "/v1/me/stream",
    operation_id = "myStream",
    params(Back),
    responses(
        (status = 200, description = "신호들.", body = String, content_type = "text/event-stream"),
        (status = 429, description = "이어진 화면이 너무 많거나 한 사람이 20개를 열었다(`too_many_screens`). 화면은 5초마다 읽는다."),
    )
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
    Query(back): Query<Back>,
) -> Answer<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Listened to before the organizations are read, so that no ring falls between.
    let listening = state.live.listen(Who::Member(caller.member_id))?;
    let organizations = sqlx::query_scalar(
        "SELECT organization_id FROM member.membership_current WHERE member_id = $1",
    )
    .bind(caller.member_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(heard(
        &state.live,
        Ear::Member(caller.member_id, organizations),
        listening,
        back.heard_to(),
    ))
}

/// 중개법인의 대화가 바뀔 때마다 오는 신호(`text/event-stream`). 신호와 뜻은 회원의 것(`GET /v1/me/stream`)과 같다.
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
        &state.live,
        Ear::Staff(brokerage),
        listening,
        back.heard_to(),
    ))
}

#[cfg(test)]
mod tests {
    use chrono::{DateTime, TimeDelta, Utc};
    use uuid::Uuid;

    use super::{
        Bell, Changed, Ear, Lately, Who, HEARD_WITHIN, KEPT_FOR, OPEN_AT_ONCE, OPEN_BY_ONE,
    };

    #[test]
    fn a_screen_that_comes_back_reads_everything_only_when_it_may_have_missed_something() {
        let now = Utc::now();
        let one = Uuid::from_u128(1);
        let ear = Ear::Member(one, Vec::new());
        let changed = |of: Uuid, ago: TimeDelta| Changed {
            conversation_id: Uuid::nil(),
            rung_at: now - ago,
            members: vec![of],
            organizations: Vec::new(),
            staff_of: None,
        };
        let (minute, second) = (TimeDelta::minutes(1), TimeDelta::seconds(1));
        let mut lately = Lately::default();
        // The store was not heard yet.
        assert!(lately.missed(&ear, now, now));

        lately.from = Some(now - minute * 3);
        lately.keep(changed(one, minute * 2), now);
        lately.keep(changed(Uuid::from_u128(2), second), now);
        assert!(!lately.missed(&ear, now - minute, now));
        assert!(lately.missed(&ear, now - minute * 2 - second, now));
        // One timed a moment before may have been heard after.
        assert!(lately.missed(&ear, now - minute * 2 + HEARD_WITHIN / 2, now));
        // From before the store was heard, too long ago, and no moment there is.
        assert!(lately.missed(&ear, now - minute * 3, now));
        lately.from = Some(now - KEPT_FOR * 2);
        assert!(lately.missed(&ear, now - KEPT_FOR, now));
        assert!(lately.missed(&ear, DateTime::<Utc>::MIN_UTC, now));

        // What is too old to be asked for is let go.
        lately.keep(changed(one, TimeDelta::zero()), now + KEPT_FOR);
        assert_eq!(lately.changes.len(), 1);
    }

    #[test]
    fn one_person_keeps_no_one_else_from_opening_a_screen() {
        let bell = Bell::default();
        let one = Who::Member(Uuid::from_u128(1));
        let mut theirs: Vec<_> = (0..OPEN_BY_ONE)
            .filter_map(|_| bell.listen(one.clone()).ok())
            .collect();
        assert_eq!(theirs.len(), OPEN_BY_ONE);
        assert!(bell.listen(one.clone()).is_err());
        assert!(bell.listen(Who::Member(Uuid::from_u128(2))).is_ok());
        // One closed is one more to open.
        theirs.pop();
        assert!(bell.listen(one).is_ok());
    }

    #[test]
    fn staff_open_theirs_however_many_members_have_open() {
        let bell = Bell::default();
        let open: Vec<_> = (0..)
            .map(Uuid::from_u128)
            .map_while(|member| bell.listen(Who::Member(member)).ok())
            .collect();
        assert_eq!(open.len(), OPEN_AT_ONCE);
        assert!(bell.listen(Who::Staff("agent".to_owned())).is_ok());
        drop(open);
        assert!(bell.open.lock().is_ok_and(|open| open.is_empty()));
    }
}
