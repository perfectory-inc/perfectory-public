//! Reads the papers that wait, behind their uploads.
//!
//! A reading is a row that waits ([`super::store::ask_to_read`]). Each task takes one at a time, by writing when it
//! started: one a task died over is taken again once it can no longer be at it. An upload is drawn as pages, read,
//! painted ([`crate::papers`]) and only its painted pages kept; a paper read again is read from the pages kept.

use std::{sync::LazyLock, time::Duration};

use anyhow::Context as _;
use tokio::time::timeout;
use uuid::Uuid;

use super::{fields, sha256, values::Values, Field, Kind, MaskingWait, UnreadReason};
use crate::{
    papers::{area, open::Page, page_name, Area, Masked},
    AppState, Queries,
};

/// The rules that read papers, by their source: a paper other rules read is read again when it is sent again.
pub static RULES: LazyLock<String> = LazyLock::new(|| {
    let source: [&[u8]; 6] = [
        include_bytes!("../papers/rows.rs"),
        include_bytes!("cells.rs"),
        include_bytes!("corporation.rs"),
        include_bytes!("fields.rs"),
        include_bytes!("forms.rs"),
        include_bytes!("values.rs"),
    ];
    sha256(&source.concat())
});

/// The pages the machine may read in a day (`x-member.papers`).
#[derive(Clone, Copy, Debug)]
pub struct DaysReading {
    /// Of every member's papers.
    pub all: i64,
    /// Of one member's.
    pub each: i64,
}

/// How often a task looks for a paper when none waited.
const EVERY: Duration = Duration::from_secs(5);
/// How many papers a task of the service reads at once, so one long deed keeps no certificate waiting.
const AT_ONCE: usize = 2;
/// The most a reading takes, well under the five minutes after which another task takes it.
const WITHIN: Duration = Duration::from_secs(270);
/// The most opening a file takes of it.
const OPENS_WITHIN: Duration = Duration::from_secs(120);

/// Reads papers while the service runs.
pub async fn run(state: AppState) {
    let tasks = (0..AT_ONCE).map(|_| async {
        loop {
            match next(&state).await {
                Ok(true) => {}
                Ok(false) => tokio::time::sleep(EVERY).await,
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "the papers that wait cannot be read"
                    );
                    tokio::time::sleep(EVERY).await;
                }
            }
        }
    });
    futures_util::future::join_all(tasks).await;
}

/// A reading taken, and its paper.
#[derive(sqlx::FromRow)]
struct Taken {
    reading_id: Uuid,
    document_id: Uuid,
    member_id: Uuid,
    kind: Kind,
    object_key: String,
    /// The day has room for it.
    room: bool,
    /// It was tried before, an hour or more after it was asked for.
    given_up: bool,
}

/// The next paper to read, this task's from now on. Certificates first: a member waits at the form. While the day is used
/// up an upload waits for room, but no longer than the bucket is sure to keep the file (a day).
async fn take(state: &AppState) -> sqlx::Result<Option<Taken>> {
    sqlx::query_as(
        "WITH day AS MATERIALIZED ( \
             SELECT d.member_id, r.pages FROM member.document_reading r JOIN member.document d USING (document_id) \
             WHERE r.done_by = 'machine' AND NOT r.held AND d.source = 'upload' \
               AND r.finished_at > now() - interval '1 day') \
         UPDATE member.document_reading r SET started_at = now() \
         FROM (SELECT q.reading_id, d.document_id, d.member_id, d.kind, d.object_key, s.room, \
                      q.started_at IS NOT NULL AND q.recorded_at < now() - interval '1 hour' AS given_up \
               FROM member.document_reading q JOIN member.document d USING (document_id) \
               JOIN member.member v ON v.member_id = d.member_id AND v.left_at IS NULL \
               CROSS JOIN LATERAL (SELECT (SELECT coalesce(sum(pages), 0) FROM day) < $1 \
                    AND (SELECT coalesce(sum(pages), 0) FROM day WHERE day.member_id = d.member_id) < $2 AS room) s \
               WHERE q.finished_at IS NULL AND d.stored_at IS NOT NULL \
                 AND (q.started_at IS NULL OR q.started_at < now() - interval '5 minutes') \
                 AND (s.room OR (q.recorded_at < now() - interval '20 hours' AND NOT EXISTS ( \
                      SELECT FROM member.document_reading f \
                      WHERE f.document_id = d.document_id AND f.finished_at IS NOT NULL))) \
               ORDER BY d.kind = 'business_certificate' DESC, q.recorded_at, q.reading_id \
               LIMIT 1 FOR UPDATE OF q SKIP LOCKED) n \
         WHERE r.reading_id = n.reading_id \
         RETURNING n.reading_id, n.document_id, n.member_id, n.kind, n.object_key, n.room, n.given_up",
    )
    .bind(state.queries.days_reading.all)
    .bind(state.queries.days_reading.each)
    .fetch_optional(&state.pool)
    .await
}

/// Reads one paper that waits: whether there was one. One that fails is tried again in a minute, and left to staff an
/// hour after it was asked for.
///
/// # Errors
/// The store cannot be reached.
pub async fn next(state: &AppState) -> anyhow::Result<bool> {
    let Some(taken) = take(state).await? else {
        return Ok(false);
    };
    let read = timeout(WITHIN, read(state, &taken)).await;
    if let Err(error) = read.context("it took too long").and_then(|read| read) {
        let document_id = taken.document_id;
        tracing::warn!(%document_id, error = format!("{error:#}"), "a paper is not read yet");
        sqlx::query(
            "UPDATE member.document_reading SET started_at = now() - interval '4 minutes' \
             WHERE reading_id = $1 AND finished_at IS NULL",
        )
        .bind(taken.reading_id)
        .execute(&state.pool)
        .await?;
    }
    Ok(true)
}

/// What was made of a paper before: its pages, and where they are.
struct Before {
    pages: i16,
    waits_for: Option<MaskingWait>,
    /// The first digits of the numbers painted, which no longer read.
    fronts: Vec<String>,
}

async fn before(state: &AppState, taken: &Taken) -> anyhow::Result<Option<Before>> {
    let newest: Option<(i16, Option<MaskingWait>)> = sqlx::query_as(
        "SELECT pages, waits_for FROM member.document_reading WHERE document_id = $1 AND finished_at IS NOT NULL \
         ORDER BY finished_at DESC, reading_id DESC LIMIT 1",
    )
    .bind(taken.document_id)
    .fetch_optional(&state.pool)
    .await?;
    // One that did not open has no page: its file is tried again while the bucket keeps it.
    let Some((pages, waits_for)) = newest.filter(|(pages, _)| *pages > 0) else {
        return Ok(None);
    };
    let read = super::store::values(
        &state.pool,
        state.vault.as_ref(),
        taken.member_id,
        taken.document_id,
    )
    .await?;
    Ok(Some(Before {
        pages,
        waits_for,
        fronts: read
            .of(Field::ResidentNumberFront)
            .map(str::to_owned)
            .collect(),
    }))
}

/// The pages of a paper read before, wherever a reading that broke off left each.
async fn pages(state: &AppState, taken: &Taken, before: &Before) -> anyhow::Result<Vec<Page>> {
    let waiting = before.waits_for.is_some();
    let mut pages = Vec::new();
    for at in 1..=usize::try_from(before.pages)? {
        let name = page_name(&taken.object_key, at);
        let store = &state.papers.store;
        let mut page = store.get(area(waiting), taken.member_id, &name).await?;
        if page.is_none() {
            page = store.get(area(!waiting), taken.member_id, &name).await?;
        }
        pages.push(page.context("a page of a paper is not there")?.into());
    }
    Ok(pages)
}

/// The pages of the file `taken` was uploaded as; none when it is gone or does not open.
async fn uploaded(state: &AppState, taken: &Taken) -> anyhow::Result<Option<Vec<Page>>> {
    let papers = &state.papers;
    let arrived = papers
        .store
        .get(Area::Arriving, taken.member_id, &taken.object_key)
        .await?;
    let Some(file) = arrived else {
        return Ok(None);
    };
    let most = most_pages(&state.queries, taken.kind);
    let opened = papers.opener.open(&file, most, OPENS_WITHIN).await?;
    Ok(opened
        .map(|opened| opened.pages)
        .filter(|pages| !pages.is_empty()))
}

/// The most pages a paper of `kind` has.
pub(super) fn most_pages(queries: &Queries, kind: Kind) -> usize {
    if kind == Kind::BusinessCertificate {
        queries.certificate_pages
    } else {
        queries.document_pages
    }
}

/// What a reading comes to.
struct Made {
    paper: Masked,
    values: Values,
    unread: Option<UnreadReason>,
}

async fn read(state: &AppState, taken: &Taken) -> anyhow::Result<()> {
    let before = before(state, taken).await?;
    let pages = match &before {
        Some(before) => Some(pages(state, taken, before).await?),
        None => uploaded(state, taken).await?,
    };
    let painted = before
        .as_ref()
        .is_some_and(|before| before.waits_for.is_none());
    let mut made = match pages {
        None => Made {
            paper: Masked::default(),
            values: Values::default(),
            unread: Some(UnreadReason::NotOpened),
        },
        // Whatever step fails, no paper is read, and paid for, without end.
        Some(pages) if !taken.room || taken.given_up => Made {
            paper: Masked {
                pages: pages.into_iter().map(|page| page.kept).collect(),
                waits_for: Some(MaskingWait::Unread),
                ..Masked::default()
            },
            values: Values::default(),
            unread: Some(UnreadReason::NoAnswer),
        },
        Some(pages) => {
            let shows_one = taken.kind == Kind::SealCertificate;
            let mut paper = state.papers.mask(pages, shows_one).await?;
            for front in before.iter().flat_map(|before| &before.fronts) {
                if !paper.fronts.contains(front) {
                    paper.fronts.push(front.clone());
                }
            }
            let mut values = values(taken.kind, &paper);
            if let Some(addresses) = &state.addresses {
                addresses.check(&mut values).await;
            }
            Made {
                values,
                unread: paper.unread,
                paper,
            }
        }
    };
    // Staff, or a reading before, painted it: only a number that shows still sends it back to them.
    if painted && made.paper.waits_for != Some(MaskingWait::StillShown) {
        made.paper.waits_for = None;
    }
    finish(state, taken, before.is_some(), &made).await
}

/// What `paper`, one of `kind`, says: nothing of one no page of which was clear, whose next photo reads better than its
/// values are checked one by one.
pub(crate) fn values(kind: Kind, paper: &Masked) -> Values {
    if paper.unread.is_some() {
        return Values::default();
    }
    let mut values = fields::read(kind, &paper.rows, &paper.fronts);
    // Another owner may be on the page that was not read.
    for owner in values.values.iter_mut().filter(|_| paper.partly_read) {
        owner.doubtful |= owner.field == Field::Owner;
    }
    values
}

/// The fields a paper of `kind` is read for that `values` lacks. A power of attorney has no set form: it is unread only
/// when nothing of it was read.
pub(crate) fn unread_fields(kind: Kind, values: &Values) -> Vec<Field> {
    let read_for: &[Field] = match kind {
        Kind::BusinessCertificate => &[
            Field::RegistrationNumber,
            Field::TradeName,
            Field::OpenedOn,
            Field::Address,
        ],
        Kind::TitleDeed => &[Field::Address, Field::Owner],
        Kind::SealCertificate => &[Field::Name, Field::IssuedOn],
        Kind::PowerOfAttorney if values.values.is_empty() => &[Field::Principal, Field::Agent],
        Kind::PowerOfAttorney | Kind::Other => &[],
    };
    read_for
        .iter()
        .copied()
        .filter(|field| values.of(*field).next().is_none())
        .collect()
}

/// Keeps what was `made` of the paper `taken`: its pages, its values, and that it was read. `again`: pages of it were kept
/// before.
async fn finish(state: &AppState, taken: &Taken, again: bool, made: &Made) -> anyhow::Result<()> {
    let Taken {
        reading_id,
        document_id,
        member_id,
        object_key,
        ..
    } = taken;
    let papers = &state.papers;
    let waiting = made.paper.waits_for.is_some();
    papers.keep(*member_id, object_key, &made.paper).await?;
    let sealed = if made.values.values.is_empty() {
        None
    } else {
        let vault = state.vault.as_ref();
        Some(made.values.seal(vault, *member_id, *reading_id).await?)
    };
    if again {
        // Before it is written down as painted: a paper that says so has no unpainted page anywhere. One this fails after
        // is read again from the pages kept.
        papers
            .store
            .delete(area(!waiting), *member_id, Some(object_key))
            .await?;
    }
    let address = match taken.kind {
        Kind::TitleDeed | Kind::PowerOfAttorney => made.values.of(Field::Address).next(),
        _ => None,
    };
    let finished = sqlx::query(
        "UPDATE member.document_reading SET finished_at = now(), pages = $2, unread_fields = $3, unread_reason = $4, \
                waits_for = $5, rules = $6, held = $7, read_values = $8, address = $9 \
         WHERE reading_id = $1 AND finished_at IS NULL",
    )
    .bind(reading_id)
    .bind(i16::try_from(made.paper.pages.len())?)
    .bind(unread_fields(taken.kind, &made.values))
    .bind(made.unread)
    .bind(made.paper.waits_for)
    .bind(&*RULES)
    .bind(!taken.room)
    .bind(sealed)
    .bind(address)
    .execute(&state.pool)
    .await?;
    if finished.rows_affected() == 0 {
        // Erased while it was read: its pages go with it.
        for area in Area::ALL {
            papers
                .store
                .delete(area, *member_id, Some(object_key))
                .await?;
        }
        return Ok(());
    }
    // It is painted and written down: no failure from here on has it read again, or kept as it arrived.
    let arriving = papers
        .store
        .delete(Area::Arriving, *member_id, Some(object_key));
    if let Err(error) = arriving.await {
        tracing::warn!(%document_id, error = format!("{error:#}"), "an uploaded paper is left for the bucket to delete");
    }
    if let Err(error) = alarm(state).await {
        tracing::warn!(%error, "the day's reading is not counted");
    }
    Ok(())
}

/// Tells from four fifths of what the machine may read in a day: an ERROR line, which the morning message counts.
async fn alarm(state: &AppState) -> sqlx::Result<()> {
    let read: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(r.pages), 0) FROM member.document_reading r JOIN member.document d USING (document_id) \
         WHERE r.done_by = 'machine' AND NOT r.held AND d.source = 'upload' AND r.finished_at > now() - interval '1 day'",
    )
    .fetch_one(&state.pool)
    .await?;
    let most = state.queries.days_reading.all;
    if read * 5 >= most * 4 {
        tracing::error!(read, most, "the day's reading of papers is nearly used up");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{unread_fields, values, Field, Kind, Masked, Values};
    use crate::{
        document::values::Value,
        papers::{reader::Word, rows::rows},
    };

    #[test]
    fn the_owners_of_a_deed_with_a_page_not_read_are_to_be_checked() {
        let on = |at: f32, left: f32, right: f32, text: &str| Word {
            text: text.to_owned(),
            confidence: 99.0,
            corners: [
                (left, at),
                (right, at),
                (right, at + 0.02),
                (left, at + 0.02),
            ],
        };
        let page = rows(
            vec![
                on(0.1, 0.1, 0.2, "소유권보존"),
                on(0.1, 0.22, 0.28, "소유자"),
                on(0.1, 0.3, 0.38, "합성주인"),
                on(0.1, 0.4, 0.68, "600101-*******"),
                on(0.1, 0.7, 0.76, "예시도"),
            ],
            (900.0, 1200.0),
        );
        for partly_read in [false, true] {
            let paper = Masked {
                rows: vec![page.clone()],
                partly_read,
                ..Masked::default()
            };
            let read = values(Kind::TitleDeed, &paper);
            let mut owners = read
                .values
                .iter()
                .filter(|value| value.field == Field::Owner)
                .peekable();
            assert!(owners.peek().is_some());
            assert!(owners.all(|owner| owner.doubtful || !partly_read));
        }
    }

    fn read(fields: &[Field]) -> Values {
        Values {
            values: fields
                .iter()
                .map(|field| Value {
                    field: *field,
                    text: "합성".to_owned(),
                    confidence: None,
                    doubtful: false,
                    region: None,
                })
                .collect(),
            ..Values::default()
        }
    }

    #[test]
    fn a_kind_misses_only_the_fields_it_is_read_for() {
        let deed = read(&[Field::Owner]);
        assert_eq!(unread_fields(Kind::TitleDeed, &deed), [Field::Address]);
        let certificate = read(&[
            Field::RegistrationNumber,
            Field::TradeName,
            Field::OpenedOn,
            Field::Address,
        ]);
        assert!(unread_fields(Kind::BusinessCertificate, &certificate).is_empty());
        let nothing = Values::default();
        assert_eq!(unread_fields(Kind::PowerOfAttorney, &nothing).len(), 2);
        let agent = read(&[Field::Agent]);
        assert!(unread_fields(Kind::PowerOfAttorney, &agent).is_empty());
        assert!(unread_fields(Kind::Other, &nothing).is_empty());
    }
}
