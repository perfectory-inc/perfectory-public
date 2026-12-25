//! A document too large for one request, served as pages: when it is cut, into how many, and what
//! is said when no cut fits. What a page holds is each document's own ([`Paged`]).

use std::ops::Range;

use anyhow::ensure;
use serde::{Deserialize, Serialize};

use crate::by_pnu_gateway_contract::section_pack_policy;
use crate::by_pnu_pack::member_length;

/// Where one page sits among its document's pages; page 1 answers the PNU's own
/// path, page `n` the path `<pnu>/<n>`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(test, derive(utoipa::ToSchema))]
pub struct PageOf {
    pub index: u32,
    pub count: u32,
}

/// What one PNU's document is served as.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Served {
    /// The document whole: its member fits what one request may copy.
    Whole(Vec<u8>),
    /// Its pages, in order, each member within the contract's page target.
    Pages(Vec<Vec<u8>>),
    /// One page saying why the document is withheld, and the reason.
    Withheld { page: Vec<u8>, reason: String },
}

/// A document that can be cut between its pieces.
pub trait Paged {
    /// Each piece a page boundary may fall between, serialized, in document order.
    fn pieces(&self) -> anyhow::Result<Vec<Vec<u8>>>;
    /// The served bytes of the page that holds `pieces`.
    fn page(&self, of: PageOf, pieces: Range<usize>) -> anyhow::Result<Vec<u8>>;
    /// Whether `pages`, joined as a reader joins them, are this document.
    fn joins(&self, pages: &[Vec<u8>]) -> anyhow::Result<bool>;
    /// The one page that holds nothing but why the document is withheld.
    fn withheld(&self, reason: &str) -> anyhow::Result<Vec<u8>>;
}

/// How `document`, whose whole bytes are `whole`, is served: whole while its gzip member fits
/// `document_max_bytes` and `whole` fits `inflated_max` when the caller bounds it, else cut into
/// pages. A document no cut fits is withheld, so one document never stops its lane (2026-10-28:
/// one PNU's 268,404-byte member refused the whole building bake six times).
///
/// # Errors
/// Returns an error when the document does not serialize or the contract cannot be read.
pub fn served(
    document: &impl Paged,
    whole: Vec<u8>,
    inflated_max: Option<u64>,
) -> anyhow::Result<Served> {
    let budget = &section_pack_policy()?.read_path.request_cpu_budget;
    let bound = usize::try_from(budget.document_max_bytes)?;
    let shares = match inflated_max {
        Some(max) => whole.len().div_ceil(usize::try_from(max)?),
        None => 1,
    };
    // Deflate adds at most 5 bytes per 16 KiB block and an 18-byte frame: a document this short
    // fits without compressing it twice.
    if shares <= 1 && whole.len() + whole.len() / 1024 + 64 <= bound {
        return Ok(Served::Whole(whole));
    }
    let member = member_length(&whole)?;
    if shares <= 1 && member <= bound {
        return Ok(Served::Whole(whole));
    }
    let target = usize::try_from(budget.pages.page_target_bytes)?;
    let max_pages = usize::try_from(budget.pages.max_pages)?;
    match paginate(
        document,
        member.div_ceil(target).max(shares),
        target,
        max_pages,
    ) {
        Ok(pages) => Ok(Served::Pages(pages)),
        // Only long, not past what a request may copy: whole is better than withheld.
        Err(_) if member <= bound => Ok(Served::Whole(whole)),
        Err(error) => {
            let reason = format!(
                "document_too_large: its {member}-byte member does not cut into at most \
                 {max_pages} pages of {target} bytes ({error:#})"
            );
            Ok(Served::Withheld {
                page: document.withheld(&reason)?,
                reason,
            })
        }
    }
}

/// The fewest pages, from `least` up to `max_pages`, whose every member is within `target`; they
/// join back into exactly `document`.
pub(crate) fn paginate(
    document: &impl Paged,
    least: usize,
    target: usize,
    max_pages: usize,
) -> anyhow::Result<Vec<Vec<u8>>> {
    let pieces = document.pieces()?;
    ensure!(pieces.len() >= 2, "nothing in it can be cut apart");
    // A piece no page can hold ends the search at once: more pages never shrink it. Only a piece
    // longer than the target can compress past it.
    for piece in pieces.iter().filter(|piece| piece.len() > target) {
        let member = member_length(piece)?;
        ensure!(
            member <= target,
            "one piece alone has a {member}-byte member"
        );
    }
    let sizes = pieces.iter().map(Vec::len).collect::<Vec<_>>();
    let mut count = least.max(2);
    let mut largest = 0;
    while count <= max_pages {
        let cut = cut(&sizes, count);
        let of = u32::try_from(cut.len())?;
        let pages = cut
            .into_iter()
            .zip(1..)
            .map(|(pieces, index)| document.page(PageOf { index, count: of }, pieces))
            .collect::<anyhow::Result<Vec<_>>>()?;
        largest = 0;
        for page in &pages {
            largest = largest.max(member_length(page)?);
        }
        if largest <= target && pages.len() >= 2 {
            ensure!(
                document.joins(&pages)?,
                "the pages do not join back into their document"
            );
            return Ok(pages);
        }
        // The largest page's overshoot says about how many more pages it takes; at least one.
        count = (count + 1).max((count * largest).div_ceil(target));
    }
    anyhow::bail!(
        "no cut into {max_pages} pages fits: the last one's largest member is {largest} bytes"
    )
}

/// Pieces of `sizes` cut into at most `count` runs of about equal size, in order, none empty.
fn cut(sizes: &[usize], count: usize) -> Vec<Range<usize>> {
    let total = sizes.iter().sum::<usize>().max(1);
    let mut runs: Vec<(usize, Range<usize>)> = Vec::new();
    let mut before = 0;
    for (piece, size) in sizes.iter().enumerate() {
        // Each piece goes to the page its middle falls in, so pages stay in document order.
        let page = ((before + size / 2) * count / total).min(count - 1);
        before += size;
        match runs.last_mut().filter(|(last, _)| *last == page) {
            Some((_, run)) => run.end = piece + 1,
            None => runs.push((page, piece..piece + 1)),
        }
    }
    runs.into_iter().map(|(_, run)| run).collect()
}
