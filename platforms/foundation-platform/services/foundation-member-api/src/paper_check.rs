//! At the service's start, three synthetic papers and a synthetic claim go the way a member's do.
//!
//! The papers are kept, opened, read by the real reader and painted, and the pages kept are read once more for the
//! digits it hid. The certificate is read once more, nothing of it kept, since one sent again is answered from what was
//! read before. The claim is a certificate's: read, claimed with what it says, and refused by the tax office, which
//! holds no such business. A paper sent again is the one kept before, and a day takes `x-member.claims.failures_per_day`
//! such claims, so starts add up to no more than that.

use std::time::Duration;

use anyhow::Context as _;
use uuid::Uuid;

use crate::{
    business::{BusinessClaim, BusinessClaimed, BusinessRefusal},
    business_document, certificate,
    papers::{page_name, Area},
    synthetic, title_deed, AppState,
};

/// A corporation's certificate; every value on it is made up, its number one the tax office cannot hold.
const CERTIFICATE: &[u8] = include_bytes!("paper_check/registration-certificate.jpg");
/// The 대표 on it.
const REPRESENTATIVE: &str = "합성대표";

/// A synthetic paper: what it is uploaded as, the last six digits of its persons' numbers, their first seven, and the
/// corporation's number that stays on it.
struct Synthetic {
    kind: &'static str,
    media_type: &'static str,
    body: &'static [u8],
    backs: &'static [&'static str],
    fronts: &'static str,
    corporation: Option<&'static str>,
}

const PAPERS: [Synthetic; 3] = [
    // As a phone takes it: tilted, at an angle, out of focus.
    Synthetic {
        kind: "seal_certificate",
        media_type: "image/jpeg",
        body: include_bytes!("paper_check/seal-certificate.jpg"),
        backs: &["234567"],
        fronts: "7001011",
        corporation: None,
    },
    // A deed of three pages, uploaded as the kind that asks for no listing.
    Synthetic {
        kind: "power_of_attorney",
        media_type: "application/pdf",
        body: include_bytes!("paper_check/title-deed.pdf"),
        backs: &["908172", "817263"],
        fronts: "9003033,9306062",
        corporation: Some("1101111234569"),
    },
    // A corporation's registration certificate, its number without a check digit as since the rule of 2024-11-29: only
    // its label, read, says whose it is.
    Synthetic {
        kind: "power_of_attorney",
        media_type: "image/jpeg",
        body: CERTIFICATE,
        backs: &[],
        fronts: "",
        corporation: Some("1101110123456"),
    },
];

/// What came of one paper; nothing a paper says.
#[derive(Debug)]
#[allow(dead_code, reason = "read in the log, by its Debug")]
pub struct Report {
    /// The kind it was uploaded as.
    pub kind: &'static str,
    /// Its pages kept.
    pub pages: i16,
    /// Why it waits for staff, if it does.
    pub waits_for: Option<String>,
    /// Whether the numbers' first digits kept are the ones on it.
    pub fronts_kept: bool,
    /// Pages kept that the reader took again.
    pub pages_read_again: usize,
    /// Pages kept that still say four digits in a row of a number's last six.
    pub pages_still_showing: usize,
    /// Whether the corporation's number still reads, when it has one.
    pub corporation_reads: Option<bool>,
    /// Whether what was uploaded is still kept.
    pub original_left: bool,
}

/// Runs the checks and logs what came of each. A claim that comes to anything but the tax office's no match alarms;
/// one it was not asked of, or did not answer, only says so.
pub async fn run(state: AppState) {
    match check(&state).await {
        Ok(reports) => {
            tracing::info!(?reports, most_memory = ?most_memory(), "the synthetic papers were checked");
        }
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "the synthetic papers were not checked"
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
        Ok("no_match") => tracing::info!(
            "the synthetic claim was checked: the tax office answered that it holds no such business"
        ),
        Ok(came_to @ ("tax_office_no_answer" | "too_many_today")) => {
            tracing::warn!(came_to, "the synthetic claim was not checked");
        }
        Ok(came_to) => tracing::error!(came_to, "the synthetic claim came to something else"),
        Err(error) => tracing::error!(
            error = format!("{error:#}"),
            "the synthetic claim could not be made"
        ),
    }
}

/// The fields a certificate gives.
const FIELDS: [&str; 7] = [
    "business_no",
    "trade_name",
    "corp_no",
    "start_date",
    "address",
    "sectors",
    "items",
];

/// Reads the synthetic certificate now, keeping nothing: the fields not read, and those read but not surely.
///
/// # Errors
/// The certificate does not open, or the reader does not answer.
pub async fn read_afresh(
    state: &AppState,
) -> anyhow::Result<(Vec<&'static str>, Vec<&'static str>)> {
    let opened = state
        .papers
        .opener
        .open(CERTIFICATE, 1, Duration::from_secs(60))
        .await?
        .context("the certificate does not open")?;
    let paper = state.papers.mask(opened.pages, false).await?;
    let reading = certificate::read(&paper.lines);
    let evidence = certificate::evidence(&paper.lines, &reading);
    let unsure = certificate::unsure(&evidence, state.queries.certificate_confidence_floor);
    let not_read = |field: &&str| !reading.traced.iter().any(|value| value.field == *field);
    let not_sure = |field: &&str| unsure.iter().any(|value| value.as_str() == Some(*field));
    Ok((
        FIELDS.into_iter().filter(not_read).collect(),
        FIELDS.into_iter().filter(not_sure).collect(),
    ))
}

/// The most memory this container has used, in bytes.
fn most_memory() -> Option<u64> {
    [
        "/sys/fs/cgroup/memory.peak",
        "/sys/fs/cgroup/memory/memory.max_usage_in_bytes",
    ]
    .iter()
    .find_map(|path| std::fs::read_to_string(path).ok()?.trim().parse().ok())
}

/// The first load member: their sign-in and id.
async fn load_member(state: &AppState) -> anyhow::Result<(&str, Uuid)> {
    let subject = state
        .synthetic
        .iter()
        .filter(|(_, kind)| *kind == "load")
        .map(|(subject, _)| subject.as_str())
        .min()
        .context("there is no load member")?;
    let (member_id, _) = synthetic::member_ref(state, subject)
        .await?
        .context("the load member was not made")?;
    Ok((subject, member_id))
}

/// Claims the business of a synthetic certificate as the first load member, by what the certificate reads, as the
/// claim's form does: what it came to, `no_match` when the whole way works.
///
/// # Errors
/// There is no load member, the certificate is refused or not read, or the store or the vault fails.
pub async fn claim(state: &AppState) -> anyhow::Result<&'static str> {
    let (subject, member_id) = load_member(state).await?;
    // A claim needs a verification that gave the 대표's name: this member's is of nobody.
    let vault = state.vault.as_ref();
    sqlx::query(
        "INSERT INTO member.identity_verification (member_id, ci_hmac, name_hash, verified_at) \
         VALUES ($1, $2, $3, now()) ON CONFLICT DO NOTHING",
    )
    .bind(member_id)
    .bind(vault.identity("synthetic:paper_check").await?)
    .bind(title_deed::name_hash(vault, REPRESENTATIVE).await?)
    .execute(&state.pool)
    .await?;
    let photo = axum::body::Bytes::from_static(CERTIFICATE);
    let read = certificate::take(state, member_id, "image/jpeg", photo)
        .await
        .map_err(|_| anyhow::anyhow!("the certificate was refused"))?;
    let value = |field: &str| {
        let text = read[field].as_str().or_else(|| read[field][0].as_str());
        text.map(str::to_owned)
            .with_context(|| format!("the certificate's {field} was not read"))
    };
    let claim = BusinessClaim {
        business_no: value("business_no")?,
        start_date: value("start_date")?,
        trade_name: value("trade_name")?,
        address: value("address")?,
        main_sector: value("sectors")?,
        main_item: value("items")?,
        representative_name: REPRESENTATIVE.to_owned(),
        agent: None,
        corp_no: Some(value("corp_no")?),
        certificate_id: Some(value("certificate_id")?.parse()?),
    };
    let claimed = state
        .queries
        .claim_business(
            &state.pool,
            state.registry.as_deref(),
            vault,
            subject,
            &claim,
        )
        .await?;
    Ok(match claimed {
        BusinessClaimed::Refused(BusinessRefusal::NoMatch(_)) => "no_match",
        BusinessClaimed::Refused(refusal) => refusal.outcome(),
        BusinessClaimed::Unavailable => "tax_office_no_answer",
        BusinessClaimed::NotNow(_) => "too_many_today",
        BusinessClaimed::NotVerified => "not_verified",
        BusinessClaimed::NotAMember => "not_a_member",
        BusinessClaimed::Joined(_) | BusinessClaimed::Claimed(_) => "confirmed",
    })
}

/// Uploads each paper as the first load member and reads what the service kept of it.
///
/// # Errors
/// There is no load member, a paper is refused, or it is not painted within five minutes.
pub async fn check(state: &AppState) -> anyhow::Result<Vec<Report>> {
    let (_, member_id) = load_member(state).await?;
    let mut reports = Vec::new();
    for paper in &PAPERS {
        let body = axum::body::Bytes::from_static(paper.body);
        let (document_id, _) =
            business_document::keep(state, member_id, paper.kind, paper.media_type, body, None)
                .await
                .map_err(|_| anyhow::anyhow!("a {} was refused", paper.kind))?;
        reports.push(look(state, paper, member_id, document_id).await?);
    }
    Ok(reports)
}

async fn look(
    state: &AppState,
    paper: &Synthetic,
    member_id: Uuid,
    document_id: Uuid,
) -> anyhow::Result<Report> {
    let (pages, waits_for, sealed) = painted(state, document_id).await?;
    let fronts = match sealed {
        Some(sealed) => {
            state
                .vault
                .open(member_id, "paper_numbers", document_id, &sealed)
                .await?
        }
        None => String::new(),
    };
    let name = format!("business-documents/{document_id}");
    let area = if waits_for.is_some() {
        Area::Waiting
    } else {
        Area::Kept
    };
    let store = &state.papers.store;
    let (mut read, mut showing, mut corporation) = (0, 0, false);
    for at in 1..=usize::try_from(pages)? {
        let page = store
            .get(area, member_id, &page_name(&name, at))
            .await?
            .context("a page is not kept")?;
        let Some(lines) = state.papers.reader.lines(&page).await? else {
            continue;
        };
        read += 1;
        let digits: String = lines
            .iter()
            .flat_map(|line| line.text.chars())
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
    Ok(Report {
        kind: paper.kind,
        pages,
        fronts_kept: fronts == paper.fronts,
        pages_read_again: read,
        pages_still_showing: showing,
        corporation_reads: paper.corporation.map(|_| corporation),
        original_left: store.get(Area::Arriving, member_id, &name).await?.is_some(),
        waits_for,
    })
}

type Painted = (i16, Option<String>, Option<Vec<u8>>);

/// What the service recorded of the paper, once it has painted it.
async fn painted(state: &AppState, document_id: Uuid) -> anyhow::Result<Painted> {
    for _ in 0..100 {
        let newest: Option<Painted> = sqlx::query_as(
            "SELECT pages, waits_for, numbers FROM member.paper_masking WHERE document_id = $1 \
             ORDER BY masked_at DESC, masking_id DESC LIMIT 1",
        )
        .bind(document_id)
        .fetch_optional(&state.pool)
        .await?;
        if let Some(newest) = newest {
            // What was uploaded is deleted right after this row.
            tokio::time::sleep(Duration::from_secs(3)).await;
            return Ok(newest);
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    anyhow::bail!("a synthetic paper is not painted after five minutes")
}
