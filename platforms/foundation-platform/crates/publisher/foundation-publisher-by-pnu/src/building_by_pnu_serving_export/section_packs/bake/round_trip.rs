//! A dong's packs laid out in memory and read back before they are written (gates 가 and 나).

use std::collections::BTreeSet;

use anyhow::{ensure, Context};

use super::super::sections::{self, PackDocument, PackProvenance};
use super::super::takeover::Explained;
use super::super::{gate, read};
use super::{BakeConfig, WithheldDocument, MAX_DIFFERING};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_pack::{Pack, PackIdentity, PackWriter};

/// What one dong's packs were checked against before they were written.
#[derive(Debug, Default)]
pub(in super::super) struct UnitCheck {
    pub(in super::super) compared: u64,
    pub(in super::super) equal: u64,
    /// The first PNUs that did not answer as they must.
    pub(in super::super) differing: Vec<String>,
    pub(in super::super) candidates: Vec<String>,
    /// Documents of the dong served as pages, and the ones withheld (root ADR-0325).
    pub(in super::super) paged: u64,
    pub(in super::super) withheld: Vec<WithheldDocument>,
    /// The switch of a takeover: documents held to their served answer, every one equal but those
    /// whose Gold row moved across catalogs (`takeover_explained`).
    pub(in super::super) takeover_compared: u64,
    pub(in super::super) takeover_explained: Explained,
}

impl UnitCheck {
    pub(super) fn tally(&mut self, pnu: &str, equal: bool) {
        self.compared += 1;
        if equal {
            self.equal += 1;
        } else if self.differing.len() < MAX_DIFFERING {
            self.differing.push(pnu.to_owned());
        }
    }

    /// Refuses a dong any of whose PNUs did not answer as it must.
    ///
    /// # Errors
    /// Names the dong and the first differing PNUs.
    pub(in super::super) fn require_equal(&self, unit: &str) -> anyhow::Result<()> {
        ensure!(
            self.equal == self.compared,
            "legal dong {unit}: {} of {} PNUs answer from the packs as they must; differing: {:?}. \
             Nothing of this dong is written",
            self.equal,
            self.compared,
            self.differing
        );
        Ok(())
    }
}

/// One dong: its documents, every baked section's pack laid out and read back in memory, the
/// gateway's answer joined from them (and from the served sections beside a section re-baked
/// alone) and compared with the object documents (gate 가), then the packs written.
/// One pack laid out for one unit of one dong: the section, the unit (the dong or one of its
/// parts), the bytes, and the documents and deletes it holds.
pub(in super::super) struct LaidOut {
    pub(in super::super) section: String,
    pub(in super::super) unit: String,
    pub(in super::super) bytes: Vec<u8>,
    pub(in super::super) documents: Vec<PackDocument>,
    pub(in super::super) deleted: Vec<String>,
}

/// The dongs a base bake cut into parts, as `(section, (dong, count))`.
pub(in super::super) type Cut = Vec<(String, (String, u32))>;

pub(in super::super) fn lay_out_pack(
    config: &BakeConfig,
    generation: u64,
    provenance: &PackProvenance,
    section: &str,
    unit: &str,
    documents: &[PackDocument],
    deleted: &[String],
) -> anyhow::Result<Vec<u8>> {
    let mut writer = PackWriter::new(PackIdentity {
        lane: config.lane.unit().to_owned(),
        section: section.to_owned(),
        generation,
        patch: config.patch.as_ref().map(|patch| patch.patch),
        unit: unit.to_owned(),
        gold_table: provenance.table.clone(),
        gold_iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
    })?;
    for (pnu, document) in entries(documents, deleted) {
        match document {
            Some(document) if document.more_pages.is_empty() => {
                writer.push_document(pnu, &sections::fragment(document, section)?)?;
            }
            // A document past one request goes in as its pages (root ADR-0325).
            Some(document) => {
                let mut pages = vec![sections::fragment(document, section)?];
                pages.extend(document.more_pages.iter().cloned());
                writer.push_pages(pnu, &pages)?;
            }
            None => writer.push_tombstone(pnu)?,
        }
        if let Some(until) = document.and_then(|document| document.superseded.as_deref()) {
            writer.supersede(pnu, until)?;
        }
    }
    writer.finish()
}

pub(super) fn entries<'a>(
    documents: &'a [PackDocument],
    deleted: &'a [String],
) -> Vec<(&'a str, Option<&'a PackDocument>)> {
    let mut entries: Vec<(&str, Option<&PackDocument>)> = documents
        .iter()
        .map(|document| (document.pnu.as_str(), Some(document)))
        .chain(deleted.iter().map(|pnu| (pnu.as_str(), None)))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries
}

/// Gate (가) on one dong, before anything is written.
///
/// - Every baked section's pack, read back from its bytes, holds exactly the fragment the
///   document cuts; anything else is a format defect and stops the run.
/// - The gateway's answer for every document, joined from the baked packs and the `served`
///   sections beside them (a section re-baked alone), is compared byte for byte with the object
///   document the same row renders; every other PNU the served sections answer must not answer
///   as a document. Both are tallied in [`UnitCheck`], so `equal` is counted, not assumed.
/// - Every delete answers as a tombstone.
pub(in super::super) fn check_round_trip(
    lane: ByPnuLane,
    laid_out: &[LaidOut],
    served: &[read::SectionPacksOfUnit],
    documents: &[PackDocument],
    deleted: &[String],
    patch: Option<u64>,
    candidates_per_million: Option<u64>,
) -> anyhow::Result<UnitCheck> {
    let candidates_per_million = match candidates_per_million {
        Some(rate) => rate,
        None => {
            crate::by_pnu_gateway_contract::section_pack_policy()?
                .cutover_gate
                .sample_candidates_per_million
        }
    };
    let mut baked: Vec<read::SectionPacksOfUnit> = Vec::new();
    for laid in laid_out {
        let section = &laid.section;
        let pack = Pack::read(&laid.bytes)?;
        for document in &laid.documents {
            let entry = pack.find(&document.pnu).with_context(|| {
                format!("the {section} pack {} lost {}", laid.unit, document.pnu)
            })?;
            ensure!(
                pack.document(entry)?.as_deref()
                    == Some(sections::fragment(document, section)?.as_slice()),
                "the {section} pack {} does not read back the fragment of {}",
                laid.unit,
                document.pnu
            );
            // Every page of a paged document reads back, and no other (root ADR-0325).
            ensure!(
                pack.page_count(entry) == 1 + document.more_pages.len(),
                "the {section} pack {} holds {} pages of {}, not {}",
                laid.unit,
                pack.page_count(entry),
                document.pnu,
                1 + document.more_pages.len()
            );
            for (page, bytes) in (2..).zip(&document.more_pages) {
                ensure!(
                    pack.page(entry, page)?.as_ref() == Some(bytes),
                    "the {section} pack {} does not read back page {page} of {}",
                    laid.unit,
                    document.pnu
                );
            }
        }
        ensure!(
            pack.entries.len() == laid.documents.len() + laid.deleted.len(),
            "the {section} pack {} holds {} entries for {} documents and {} deletes",
            laid.unit,
            pack.entries.len(),
            laid.documents.len(),
            laid.deleted.len()
        );
        let entry = match baked.iter_mut().find(|known| &known.name == section) {
            Some(entry) => entry,
            None => {
                baked.push(read::SectionPacksOfUnit {
                    name: section.clone(),
                    patches: Vec::new(),
                    bases: Vec::new(),
                });
                baked.last_mut().context("a section was just pushed")?
            }
        };
        match patch {
            Some(number) => entry.patches.push((number, pack)),
            None => entry.bases.push(pack),
        }
    }
    // Every document and delete is in exactly one unit of each baked section.
    for section in &baked {
        let held = section
            .patches
            .iter()
            .map(|(_, pack)| pack)
            .chain(section.bases.iter())
            .map(|pack| pack.entries.len())
            .sum::<usize>();
        ensure!(
            held == documents.len() + deleted.len(),
            "the {} packs of this dong hold {held} entries for {} documents and {} deletes",
            section.name,
            documents.len(),
            deleted.len()
        );
    }
    // The `places` index (root ADR-0646 §6.2) is no part of a document: its packs read back above
    // are its whole check, and each delete must be its tombstone.
    let contract = lane.section_packs()?;
    if laid_out
        .first()
        .is_some_and(|laid| contract.is_index(&laid.section))
    {
        let mut check = UnitCheck::default();
        for document in documents {
            check.tally(&document.pnu, true);
        }
        for pnu in deleted {
            let mut tombstone = false;
            for section in &baked {
                tombstone |= matches!(read::find(section, pnu)?, read::Found::Tombstone { .. });
            }
            ensure!(
                tombstone,
                "the {} packs do not answer {pnu} as deleted",
                laid_out[0].section
            );
        }
        return Ok(check);
    }
    // Contract order; a section neither baked here nor served beside them has no pack in this
    // dong, and a document then cannot answer.
    let mut joined = Vec::new();
    for name in contract.document_sections() {
        joined.push(
            baked
                .iter()
                .chain(served)
                .find(|section| &section.name == name)
                .cloned()
                .unwrap_or_else(|| read::SectionPacksOfUnit {
                    name: name.clone(),
                    patches: Vec::new(),
                    bases: Vec::new(),
                }),
        );
    }
    let packs = read::UnitPacks {
        lane,
        sections: joined,
    };
    let mut check = UnitCheck::default();
    for document in documents {
        let answer = match read::resolve(&packs, &document.pnu) {
            // The bake reads back what it just wrote, under this release's schema.
            Ok(read::Resolved::Document(fragments)) => read::joined_bytes(
                lane,
                &[crate::by_pnu_serving_manifest_publish::document_schema_version(lane)],
                &fragments,
            )
            .ok(),
            _ => None,
        };
        check.tally(
            &document.pnu,
            answer.as_deref() == Some(document.bytes.as_slice()),
        );
        if patch.is_none() && gate::is_sample_candidate_at(&document.pnu, candidates_per_million)? {
            check.candidates.push(document.pnu.clone());
        }
    }
    let rendered = documents
        .iter()
        .map(|document| document.pnu.as_str())
        .chain(deleted.iter().map(String::as_str))
        .collect::<BTreeSet<_>>();
    let mut beside = BTreeSet::new();
    for section in served {
        for pack in section
            .patches
            .iter()
            .map(|(_, pack)| pack)
            .chain(section.bases.iter())
        {
            beside.extend(
                pack.entries
                    .iter()
                    .map(|entry| entry.pnu.as_str())
                    .filter(|pnu| !rendered.contains(pnu)),
            );
        }
    }
    for pnu in beside {
        let answers = !matches!(
            read::resolve(&packs, pnu),
            Ok(read::Resolved::Tombstone | read::Resolved::Absent)
        );
        if answers {
            check.tally(pnu, false);
        }
    }
    for pnu in deleted {
        ensure!(
            matches!(read::resolve(&packs, pnu)?, read::Resolved::Tombstone),
            "the packs do not answer {pnu} as deleted"
        );
    }
    Ok(check)
}
