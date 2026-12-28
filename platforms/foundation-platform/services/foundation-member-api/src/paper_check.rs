//! At the service's start, three synthetic papers and a synthetic claim go the way a member's do.
//!
//! The papers are kept, opened, read by the real reader and painted, and the pages kept are read once more for the
//! digits it hid. The certificate is read once more, nothing of it kept, since one sent again is answered from what was
//! read before. The claim is by what the certificate reads, and refused by the tax office, which holds no such
//! business. A paper sent again is the one kept before, and a day takes `x-member.claims.failures_per_day` such claims,
//! which staff do not see, so starts add up to no more than that.

use std::time::Duration;

use anyhow::Context as _;
use axum::http::{header::CONTENT_TYPE, HeaderMap, HeaderValue};
use uuid::Uuid;

use crate::{
    claim::{
        self,
        http::{NewBusinessClaim, NewClaim},
    },
    document::{self, values::Values, Field, Kind, MaskingWait},
    identity::{keep, name_is, NameIs, VerifiedPerson},
    papers::{area, page_name, Area},
    synthetic, AppState,
};

/// A synthetic paper: what it is uploaded as, the last six digits of its persons' numbers, the first seven kept of them,
/// and the corporation's number that stays on it.
struct Synthetic {
    kind: Kind,
    media_type: &'static str,
    body: &'static [u8],
    backs: &'static [&'static str],
    front: Option<&'static str>,
    corporation: Option<&'static str>,
}

/// A corporation's certificate, its number without a check digit as since the rule of 2024-11-29: only its label, read,
/// says whose it is. Every value on it is made up, its business's number one the tax office cannot hold.
const CERTIFICATE: Synthetic = Synthetic {
    kind: Kind::BusinessCertificate,
    media_type: "image/jpeg",
    body: include_bytes!("paper_check/registration-certificate.jpg"),
    backs: &[],
    front: None,
    corporation: Some("1101110123456"),
};
/// The 대표 on it.
const REPRESENTATIVE: &str = "합성대표";

const PAPERS: [Synthetic; 3] = [
    CERTIFICATE,
    // As a phone takes it: tilted, at an angle, out of focus.
    Synthetic {
        kind: Kind::SealCertificate,
        media_type: "image/jpeg",
        body: include_bytes!("paper_check/seal-certificate.jpg"),
        backs: &["234567"],
        front: Some("7001011"),
        corporation: None,
    },
    // A deed of three pages, uploaded as the kind that asks for no listing.
    Synthetic {
        kind: Kind::PowerOfAttorney,
        media_type: "application/pdf",
        body: include_bytes!("paper_check/title-deed.pdf"),
        backs: &["908172", "817263"],
        front: None,
        corporation: Some("1101111234569"),
    },
];

/// What came of one paper; nothing a paper says.
#[derive(Debug)]
#[allow(dead_code, reason = "read in the log, by its Debug")]
pub struct Report {
    /// The kind it was uploaded as.
    pub kind: Kind,
    /// Its pages kept.
    pub pages: i16,
    /// Why it waits for staff, if it does.
    pub waits_for: Option<MaskingWait>,
    /// The first seven digits kept are the paper's.
    pub front_kept: bool,
    /// Its kept pages that were read once more.
    pub pages_read_again: usize,
    /// Those that still show four digits in a row of a number's last six.
    pub pages_still_showing: usize,
    /// Its corporation's number still reads.
    pub corporation_reads: Option<bool>,
    /// The file that was uploaded is still kept.
    pub original_left: bool,
}

/// Runs the checks and logs what came of each. A claim that comes to anything but the tax office's no match alarms;
/// one it was not asked of, or did not answer, only says so.
pub async fn run(state: AppState) {
    match check(&state).await {
        Ok(reports) => {
            tracing::info!(reports = ?reports, most_memory = most_memory(), "the synthetic papers were checked");
        }
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the synthetic papers could not be checked"
            );
        }
    }
    match read_afresh(&state).await {
        Ok((not_read, unsure)) if not_read.is_empty() => {
            tracing::info!(?unsure, "the synthetic certificate was read now");
        }
        Ok((not_read, _)) => {
            tracing::error!(?not_read, "the synthetic certificate was not read whole");
        }
        Err(error) => tracing::warn!(
            error = format!("{error:#}"),
            "the synthetic certificate was not read"
        ),
    }
    match claim(&state).await {
        Ok(came_to) => match came_to.as_str() {
            "values_differ" => tracing::info!(
                "the synthetic claim was checked: the tax office answered that it holds no such business"
            ),
            "unavailable" | "too_many_failures" | "still_answering" => {
                tracing::warn!(came_to, "the synthetic claim was not checked");
            }
            _ => tracing::error!(came_to, "the synthetic claim came to something else"),
        },
        Err(error) => tracing::error!(
            error = format!("{error:#}"),
            "the synthetic claim could not be made"
        ),
    }
}

/// The fields a corporation's certificate gives.
const FIELDS: [Field; 8] = [
    Field::RegistrationNumber,
    Field::TradeName,
    Field::CorporateRegistrationNumber,
    Field::OpenedOn,
    Field::Representative,
    Field::Address,
    Field::Sector,
    Field::Item,
];

/// A value read but not surely: its field, the reader's confidence, and whether what is known of it speaks against it.
pub type Unsure = (Field, Option<f32>, bool);

/// Reads the synthetic certificate now, keeping nothing: the fields not read, and those read but not surely.
///
/// # Errors
/// The certificate does not open, or the reader does not answer.
pub async fn read_afresh(state: &AppState) -> anyhow::Result<(Vec<Field>, Vec<Unsure>)> {
    let opened = state
        .papers
        .opener
        .open(CERTIFICATE.body, 1, Duration::from_secs(60))
        .await?
        .context("the certificate does not open")?;
    let paper = state.papers.mask(opened.pages, false).await?;
    let read = document::read::values(CERTIFICATE.kind, &paper);
    let not_read = |field: &Field| read.of(*field).next().is_none();
    let floor = state.queries.certificate_confidence_floor;
    let unsure = read.values.iter().filter(|value| value.is_unsure(floor));
    Ok((
        FIELDS.into_iter().filter(not_read).collect(),
        unsure
            .map(|value| (value.field, value.confidence, value.doubtful))
            .collect(),
    ))
}

/// The most memory this container has used, in bytes.
fn most_memory() -> Option<u64> {
    [
        "/sys/fs/cgroup/memory.peak",
        "/sys/fs/cgroup/memory/memory.max_usage_in_bytes",
    ]
    .into_iter()
    .find_map(|path| std::fs::read_to_string(path).ok()?.trim().parse().ok())
}

/// The first load member.
async fn load_member(state: &AppState) -> anyhow::Result<Uuid> {
    let subject = state
        .synthetic
        .iter()
        .filter(|(_, kind)| *kind == "load")
        .map(|(subject, _)| subject)
        .min()
        .context("there is no load member")?;
    let load = synthetic::known(state, subject)
        .await?
        .context("the load member was not made")?;
    Ok(load.member_id)
}

/// Uploads each paper as the first load member and reads what the service kept of it.
///
/// # Errors
/// There is no load member, a paper is refused, or it is not read within five minutes.
pub async fn check(state: &AppState) -> anyhow::Result<Vec<Report>> {
    let member_id = load_member(state).await?;
    let mut reports = Vec::new();
    for paper in &PAPERS {
        let kept = send(state, member_id, paper).await?;
        reports.push(look(state, paper, member_id, &kept).await?);
    }
    Ok(reports)
}

/// Claims the business of the synthetic certificate as the first load member, by what the certificate reads.
///
/// Answers the word of what refused it, `values_differ` when the whole way works, or the claim's state.
///
/// # Errors
/// There is no load member, the certificate is refused or not read, or the store or the vault fails.
pub async fn claim(state: &AppState) -> anyhow::Result<String> {
    let member_id = load_member(state).await?;
    // A claim needs a verification that gave the 대표's name: this member's is of nobody.
    let vault = state.vault.as_ref();
    if name_is(&state.pool, vault, member_id, REPRESENTATIVE).await? != NameIs::Theirs {
        let nobody = VerifiedPerson {
            agency: "synthetic",
            ci: "synthetic:paper_check".to_owned(),
            name: REPRESENTATIVE.to_owned(),
            phone: None,
            given: "{}".to_owned(),
        };
        let ci_hmac = vault.identity(&nobody.ci).await?;
        keep(&state.pool, vault, member_id, (&ci_hmac, &nobody)).await?;
    }
    let paper = send(state, member_id, &CERTIFICATE).await?;
    let read = values(state, member_id, &paper).await?;
    let value = |field: Field| {
        let text = read.of(field).next().map(str::to_owned);
        text.with_context(|| format!("the certificate's {field:?} was not read"))
    };
    let new = NewClaim::Business(Box::new(NewBusinessClaim {
        registration_number: value(Field::RegistrationNumber)?,
        opened_on: value(Field::OpenedOn)?.parse()?,
        representative_name: REPRESENTATIVE.to_owned(),
        trade_name: value(Field::TradeName)?,
        address: value(Field::Address)?,
        sector: Some(value(Field::Sector)?),
        item: Some(value(Field::Item)?),
        corporate_registration_number: Some(value(Field::CorporateRegistrationNumber)?),
        certificate_id: Some(paper.document_id),
        delegated: None,
        instead_of: None,
    }));
    let claim_id = match claim::file::file(state, member_id, &new).await {
        Ok(claim_id) => claim_id,
        Err(problem) => {
            let told = serde_json::to_value(problem)?;
            return Ok(told["code"].as_str().unwrap_or_default().to_owned());
        }
    };
    let mut reads = state.pool.acquire().await?;
    let kept = claim::store::one(&mut reads, claim_id)
        .await?
        .context("the claim is not kept")?;
    drop(reads);
    if kept.ask_again_at.is_some() {
        // Nobody waits for the answer: the next start asks anew.
        claim::file::withdraw(state, member_id, claim_id)
            .await
            .map_err(|_| anyhow::anyhow!("the claim was not taken back"))?;
        return Ok("unavailable".to_owned());
    }
    let word = match kept.refusal_reason {
        Some(reason) => serde_json::to_value(reason)?,
        None => serde_json::to_value(kept.state)?,
    };
    Ok(word.as_str().unwrap_or_default().to_owned())
}

/// A paper kept and read.
struct Kept {
    document_id: Uuid,
    object_key: String,
    pages: i16,
    waits_for: Option<MaskingWait>,
}

/// Uploads `paper` as `member_id`, and waits until the service has read it.
async fn send(state: &AppState, member_id: Uuid, paper: &Synthetic) -> anyhow::Result<Kept> {
    let headers =
        HeaderMap::from_iter([(CONTENT_TYPE, HeaderValue::from_static(paper.media_type))]);
    let to = document::http::Upload {
        kind: paper.kind,
        listing_id: None,
        statement: paper
            .kind
            .gives_power()
            .then_some(document::Statement::Genuine),
    };
    let document_id = document::upload::upload(state, member_id, to, &headers, paper.body)
        .await
        .map_err(|_| anyhow::anyhow!("a {:?} was refused", paper.kind))?;
    for _ in 0..100 {
        // What waits to be read again under new rules is not read yet.
        let newest: Option<(String, i16, Option<MaskingWait>)> = sqlx::query_as(
            "SELECT d.object_key, r.pages, r.waits_for FROM member.document d \
             JOIN LATERAL (SELECT * FROM member.document_reading WHERE document_id = d.document_id \
                  ORDER BY recorded_at DESC, reading_id DESC LIMIT 1) r ON r.finished_at IS NOT NULL \
             WHERE d.document_id = $1",
        )
        .bind(document_id)
        .fetch_optional(&state.pool)
        .await?;
        // What was uploaded is deleted right after its reading is kept.
        tokio::time::sleep(Duration::from_secs(3)).await;
        if let Some((object_key, pages, waits_for)) = newest {
            return Ok(Kept {
                document_id,
                object_key,
                pages,
                waits_for,
            });
        }
    }
    anyhow::bail!("a synthetic paper is not read after five minutes")
}

async fn values(state: &AppState, member_id: Uuid, paper: &Kept) -> anyhow::Result<Values> {
    let vault = state.vault.as_ref();
    document::store::values(&state.pool, vault, member_id, paper.document_id).await
}

async fn look(
    state: &AppState,
    paper: &Synthetic,
    member_id: Uuid,
    kept: &Kept,
) -> anyhow::Result<Report> {
    let values = values(state, member_id, kept).await?;
    let front_kept = values.of(Field::ResidentNumberFront).next() == paper.front;
    let store = &state.papers.store;
    let (mut read, mut showing, mut corporation) = (0, 0, false);
    for at in 1..=usize::try_from(kept.pages)? {
        let name = page_name(&kept.object_key, at);
        let page = store
            .get(area(kept.waits_for.is_some()), member_id, &name)
            .await?
            .context("a page is not kept")?;
        let Some(rows) = state.papers.rows(&page).await? else {
            continue;
        };
        read += 1;
        let digits: String = rows
            .iter()
            .flat_map(|row| row.letters().map(|letter| letter.says))
            .filter(char::is_ascii_digit)
            .collect();
        corporation |= paper.corporation.is_some_and(|kept| digits.contains(kept));
        showing += usize::from(paper.backs.iter().any(|back| {
            (0..3).any(|from| {
                back.get(from..from + 4)
                    .is_some_and(|part| digits.contains(part))
            })
        }));
    }
    let arrived = store
        .get(Area::Arriving, member_id, &kept.object_key)
        .await?;
    Ok(Report {
        kind: paper.kind,
        pages: kept.pages,
        waits_for: kept.waits_for,
        front_kept,
        pages_read_again: read,
        pages_still_showing: showing,
        corporation_reads: paper.corporation.map(|_| corporation),
        original_left: arrived.is_some(),
    })
}
