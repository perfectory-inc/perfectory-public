//! One-off: three synthetic papers go the way a member's do in the running service.
//!
//! They are kept, opened, read by the real reader and painted, and the pages kept are read once more for the digits it
//! hid. Removed once it has run in production.

use std::time::Duration;

use anyhow::Context as _;
use uuid::Uuid;

use crate::{
    business_document,
    papers::{page_name, Area},
    synthetic, AppState,
};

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
        body: include_bytes!("paper_check/registration-certificate.jpg"),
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

/// Runs the check and logs what came of it.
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

/// Uploads each paper as the first load member and reads what the service kept of it.
///
/// # Errors
/// There is no load member, a paper is refused, or it is not painted within five minutes.
pub async fn check(state: &AppState) -> anyhow::Result<Vec<Report>> {
    let subject = state
        .synthetic
        .iter()
        .filter(|(_, kind)| *kind == "load")
        .map(|(subject, _)| subject)
        .min()
        .context("there is no load member")?;
    let (member_id, _) = synthetic::member_ref(state, subject)
        .await?
        .context("the load member was not made")?;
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
