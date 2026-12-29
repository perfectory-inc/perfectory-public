//! `run-by-pnu-bake`: a section-pack lane's bake as one AWS lane command
//! (B5 of the Basin move).
//!
//! The host ran it as `by-pnu-serving-bake.sh <lane>`; this is that script's path for a lane that
//! serves section packs baked from a table of appended row versions (the own-producer kinds), each
//! step the same publisher command started as a child of this one with this run's environment: the
//! served state (`show-<lane>-by-pnu-serving-state`), the change set
//! (`export-gold-versions-change-set`), the export by PNU-prefix shards with its retries and splits
//! (`export-<lane>-by-pnu-section-packs`), the publish (`publish-<lane>-by-pnu-section-packs`) and
//! the retirement of superseded generations (`retire-<lane>-superseded-pack-generations`). Only this
//! command reports to Dagster.
//!
//! Where AWS has no host file, the lane differs from the host:
//! - what a cut run leaves to resume (its progress, shard plan and shard summaries) is in the lane's
//!   state folder, which the lane saves as its state object after every run, cut or not;
//! - the operator's full bake is the attended run's reason (`FORCE_FULL_REASON`, from its run tag),
//!   not a console request file;
//! - a code change bakes the lane whole: while Dagster gives the run the lane's unsettled code version
//!   (`code_change::rebuild`), it bakes a full generation even of the Gold head the packs already reflect;
//! - a takeover bakes the head of the lane's table whole: the takeover verdict is the T17 compare
//!   (coordinator 2026-12-04), not the host's build pair;
//! - it bakes only a Gold built from the place release served now or a later one ([`follow::older_places`]):
//!   every lane's documents and the number table then name one set of places, drawn from one parcel
//!   edition. Until its Gold is rebuilt it waits, and what is served stays;
//! - what it bakes is of the edition of that release ([`Lane::manifest_of`]): the one in service is replaced in
//!   place, and a later one gets a manifest of its own, which no door reads until every door's part of
//!   it is built and the edition file names it: the parcel lane's run does that at its end ([`switch`]), and
//!   while a door's part is missing it is not ready, so the waiting tick asks again;
//! - a lane whose documents are found by an index of numbers (`gold.place_number`) bakes a change set of
//!   both tables, between the numbers the reflected Gold pins and those its Gold pins, and publishes
//!   only a bundle whose every number finds a document (`check-parcel-numbers`);
//! - a lane whose rows another lane's documents place (the unit prices, under the building lane's
//!   PNUs) waits until that lane serves a Gold built from the same inputs ([`follow`]), the host's
//!   `lane_follow_gate.py`;
//! - an attended run may bake a full generation's first shards alone (`PREFIXES`, one 시도's PNU
//!   prefix) and publish nothing: its documents are read and compared before the rest is baked, and
//!   the next run resumes the same generation with every other shard (`plan::cover`);
//! - an attended run may name a 시도 to verify (`VERIFY_SIDO`): it bakes nothing, and a sample of
//!   that 시도's Gold rows is held to the served packs and the live hostname
//!   (`verify-<lane>-served-against-gold`), the `served_matches_gold` check's finding.
//!
//! Every lane bakes a table of appended row versions: the parcel and building lanes their profiles,
//! each contract lane its `gold_table`.

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{bail, ensure, Context};
use foundation_publisher_by_pnu::building_by_pnu_serving_export::section_packs::numbers;
use foundation_publisher_by_pnu::{
    by_pnu_serving_manifest_publish,
    by_pnu_serving_pins::{past_of, pins_at},
    by_pnu_serving_store::MANIFEST_KEY,
};
use foundation_publisher_core::{
    by_pnu_gateway_contract::ByPnuLane,
    code_change,
    lakehouse_catalog::{CatalogSettings, TokenHandover},
    pipes,
    public_data_control_support::read_json,
    r2_layout::by_pnu,
    serving_edition::{self, ServingEdition},
};
use lakehouse_domain::GOLD_PLACE_ID_REGISTRY;
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    closings_left_out,
    industrial_complex_gold_profile_store::{ProfileObjectStore, ProfileStoreConfig},
};
use foundation_shared_kernel::settings;

mod follow;
mod plan;
mod switch;

use plan::{Bake, Change, ChangeSet, LaneState, Mode, Progress, Served, Shard};

const PREFIX: &str = "FOUNDATION_PLATFORM_BY_PNU_BAKE";
const ATTEMPTS: u32 = 6;
const RETRY_SECONDS: u64 = 45;
const MAX_CONCURRENCY: &str = "128";
/// The export's exit code for inputs it refuses: a retry refuses again.
const EXPORT_REFUSED: i32 = 65;
const PROGRESS: &str = "in-progress-packs.json";
/// What the change set of an index's numbers puts before its files' names.
const NUMBERS: &str = "numbers-";
/// The shards of one full bake, baked and left, in that bake's own folder: a bake that starts over
/// splits its own table afresh, not as a cut bake of another Gold had to.
const SHARD_PLAN: &str = "shard-plan.txt";
/// The store of the lane's packs: the lakehouse bucket. Decided once for the run, given to every step
/// by [`Lane::child`], and opened before anything is baked, so a run that cannot reach its bucket stops
/// at its start (2026-12-10: the first full bake on AWS, the court auction's, baked 55 977 documents
/// and only its publish, which had been given no driver, refused the local one).
const STORAGE_DRIVER: &str = "r2";

fn lane_env(name: &str) -> anyhow::Result<String> {
    Ok(settings::required(&format!("{PREFIX}_{name}"))?)
}

/// One run of the lane's bake.
///
/// # Errors
/// A step fails, the served state refuses this lane, or what the run baked is not whole.
pub(crate) fn run_lane() -> anyhow::Result<()> {
    let name = lane_env("LANE")?;
    let lane =
        ByPnuLane::named(&name)?.with_context(|| format!("the contract names no {name} lane"))?;
    let store = ProfileObjectStore::open(&ProfileStoreConfig::parse(STORAGE_DRIVER, None)?)
        .with_context(|| format!("{name}: the lane's packs are in the lakehouse bucket"))?;
    println!(
        "by-pnu-bake {name}: packs in bucket {}",
        store.bucket().unwrap_or_default()
    );
    let gold_table = by_pnu_serving_manifest_publish::gold_table(lane);
    ensure!(
        lakehouse_domain::replaced_of(gold_table.as_str()).is_some(),
        "{name} bakes {gold_table}, not a table of appended row versions: no change set reads it"
    );
    let bake = Lane {
        lane,
        work: PathBuf::from(lane_env("OUTPUT_DIR")?),
        state: PathBuf::from(lane_env("STATE_DIR")?),
        forced: settings::one(&format!("{PREFIX}_FORCE_FULL_REASON"))?,
        rebuild: code_change::rebuild()?,
        prefixes: plan::prefixes(settings::one(&format!("{PREFIX}_PREFIXES"))?.as_deref())?,
        driver: (lane.env("OUTPUT_STORAGE_DRIVER"), STORAGE_DRIVER.into()),
        edition: block_on(edition_of_the_last_release())?,
        tokens: block_on(async { TokenHandover::open(&CatalogSettings::from_env()?).await })
            .unwrap_or_else(|error| {
                println!("by-pnu-bake {name}: no catalog token to hand down, each step asks its own: {error:#}");
                TokenHandover::none()
            }),
    };
    // A run that publishes no pack leaves no head cold: its heads_warm check passes on 0 of 0.
    let mut findings = pipes::Findings {
        heads_warmed: Some(0),
        heads_unwarmed: Some(0),
        ..pipes::Findings::default()
    };
    let (mut rebuilt_under, mut rolled_back, mut switched) = (None, None, None);
    // An attended run that names a 시도 holds a sample of its Gold rows to what is served, the launch
    // check, and bakes nothing.
    let word = match settings::one(&format!("{PREFIX}_VERIFY_SIDO"))? {
        Some(sido) => {
            findings.served_vs_gold = Some(bake.verify(&sido)?);
            "unchanged"
        }
        None => {
            let word = bake.run(&mut findings, &mut rebuilt_under, &mut rolled_back)?;
            bake.settle(word, &mut switched, &mut rolled_back)?
        }
    };
    // The Gold head it read and what the served packs reflect at its end: the shared check
    // served_current fails when a run left them apart (orchestration/foundation_dagster/findings.py, W134).
    let mut summary = serde_json::json!({ "findings": findings });
    if let Some(version) = rebuilt_under {
        summary[code_change::REBUILT_UNDER] = version.into();
    }
    if let Some(why) = rolled_back {
        summary["rolled_back"] = why.into();
    }
    if let Some(edition) = switched {
        summary["edition"] = edition;
    }
    pipes::outcome(word, Some(&summary));
    Ok(())
}

/// `switch-parcel-edition`: the edition file's first writing, and the way back to the edition before
/// the one in service, by hand ([`switch::by_hand`]).
///
/// # Errors
/// There is no such edition, or a door is not ready for it: the one in service stays.
pub(crate) fn switch_edition() -> anyhow::Result<()> {
    block_on(switch::by_hand())
}

struct Lane {
    lane: ByPnuLane,
    /// The run's own folder: gone with the task.
    work: PathBuf,
    /// What a cut run leaves to resume: kept as the lane's state object.
    state: PathBuf,
    forced: Option<String>,
    /// The code version the run rebuilds under, unsettled: the packs are baked whole again under it.
    rebuild: Option<String>,
    /// An attended run's PNU prefixes: a full bake bakes their shards alone and publishes nothing.
    prefixes: Vec<String>,
    /// [`STORAGE_DRIVER`] under the lane's name for it, set on every step.
    driver: (String, OsString),
    /// The edition file and the place registry's last release, whose edition the run bakes; `None` while
    /// there is no such file, and a lane has one manifest.
    edition: Option<(ServingEdition, i64)>,
    /// The run's catalog token, handed to every step: each step is a process of its own, and each
    /// asked Cognito for a token, 20 to 35 a run (`CloudTrail` `Token_POST`, 2026-12-10, W136).
    tokens: TokenHandover,
}

/// `future` from this synchronous command, inside the publisher's multi-threaded runtime.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::task::block_in_place(|| tokio::runtime::Handle::current().block_on(future))
}

/// The edition file as it is now, and the last release of the place registry.
async fn edition_of_the_last_release() -> anyhow::Result<Option<(ServingEdition, i64)>> {
    let Some(file) = serving_edition::read().await? else {
        return Ok(None);
    };
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let releases = history(&catalog, GOLD_PLACE_ID_REGISTRY.table_name).await?;
    Ok(Some((file, follow::last_release(&releases)?)))
}

/// The lineage of `table`'s `main`, newest first.
async fn history(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Vec<IcebergSnapshotSummary>> {
    catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} has no snapshot"))
}

impl Lane {
    fn log(&self, line: &str) {
        println!("by-pnu-bake {}: {line}", self.lane.name());
    }

    fn env(&self, name: &str) -> String {
        self.lane.env(name)
    }

    /// The manifest `lane` has in the edition this run bakes.
    fn manifest_of(&self, lane: ByPnuLane) -> anyhow::Result<String> {
        match &self.edition {
            Some((file, release)) => file.documents_of(*release, lane),
            None => Ok(by_pnu::manifest_key(lane)?.to_owned()),
        }
    }

    /// The last step of the parcel lane's run, to the run's word: it puts the last release's edition in
    /// service once every door has its part of it (`switched` says what it did), waits while one lacks it, and
    /// is held (`rolled_back`) while a person keeps the edition before in service.
    fn settle(
        &self,
        word: &'static str,
        switched: &mut Option<Value>,
        rolled_back: &mut Option<String>,
    ) -> anyhow::Result<&'static str> {
        // A run of some prefixes alone published nothing, and one that waits or is held has no list to switch to.
        let asks = self.lane == ByPnuLane::Parcel
            && self.edition.is_some()
            && self.prefixes.is_empty()
            && matches!(word, "changed" | "unchanged");
        if !asks {
            return Ok(word);
        }
        Ok(match block_on(switch::settle(&self.work))? {
            switch::Step::Nothing => word,
            switch::Step::Waits(why) => {
                self.log(&format!("the edition in service stays; it waits for {why}"));
                pipes::not_ready(&why);
                if word == "unchanged" {
                    "waiting"
                } else {
                    word
                }
            }
            switch::Step::Left(why) => {
                self.log(&why);
                // A rebuild is said first: a held run settles no code version, and it would bake whole again.
                if self.rebuild.is_some() {
                    return Ok(word);
                }
                *rolled_back = Some(why);
                "held"
            }
            switch::Step::Switched(what) => {
                self.log(&format!("every door answers from another edition: {what}"));
                *switched = Some(what);
                "changed"
            }
        })
    }

    /// The run, to its word: `changed` when it published, `unchanged` when there was nothing to.
    /// `findings` gets the Gold head it read and the snapshot the served packs reflect at its end;
    /// `rebuilt_under` the rebuild a lane not cut over yet read and had nothing to write for;
    /// `rolled_back` why a lane a rollback holds did nothing (`held`).
    fn run(
        &self,
        findings: &mut pipes::Findings,
        rebuilt_under: &mut Option<String>,
        rolled_back: &mut Option<String>,
    ) -> anyhow::Result<&'static str> {
        let state_path = self.work.join("state.json");
        self.step(
            &format!("show-{}-by-pnu-serving-state", self.lane.name()),
            &[(
                foundation_shared_kernel::settings::names::BY_PNU_SERVING_STATE_PATH.to_owned(),
                state_path.clone().into(),
            )],
            "state",
        )?;
        let served = match plan::served(&read_json(&state_path, "the lane's state")?)? {
            LaneState::NotCutOver { gold } => {
                self.log("nothing to do: the lane is not cut over yet; its first packs are baked and published by command (bake-section-packs, publish-section-packs)");
                findings.gold_snapshot = gold;
                rebuilt_under.clone_from(&self.rebuild);
                return Ok("unchanged");
            }
            LaneState::Serves(served) => *served,
        };
        if let Some(why) = &served.held {
            self.log(&format!("{why}; nothing was baked"));
            // Not `waiting`, which the waiting tick would start again every quarter hour: a person lets the
            // lane go, and the release starts the bake (by_pnu_rollback.py).
            rolled_back.clone_from(&served.held);
            return Ok("held");
        }
        let Some(head) = served.gold.clone() else {
            self.log("nothing to do: the Gold table has no snapshot");
            return Ok("unchanged");
        };
        findings.gold_snapshot = Some(head.clone());
        findings.served_snapshot = served.reflected.clone();
        let rebuild = self.rebuild.as_deref();
        if served.reflected.as_deref() == Some(head.as_str())
            && !served.takeover()
            && !code_change::whole(rebuild)
        {
            self.log(&format!(
                "nothing to do: the served section packs (highest generation {}, {} patches) already reflect Gold snapshot {head}",
                served.base, served.live_patches
            ));
            self.retire()?;
            return Ok("unchanged");
        }
        let progress_path = self.state.join(PROGRESS);
        let earlier: Option<Progress> = if progress_path.is_file() {
            Some(serde_json::from_value(read_json(
                &progress_path,
                "the bake's progress",
            )?)?)
        } else {
            None
        };
        let pinned = match &earlier {
            Some(earlier) => plan::pinned(
                Some(earlier),
                &head,
                served.base,
                &served.schema_now,
                &self.baked_schemas(earlier)?,
            ),
            None => None,
        };
        // A cut bake of a Gold older than the place release starts over from the head.
        let pinned = match pinned {
            Some(gold) if self.behind_the_tables(&gold)?.is_none() => Some(gold),
            _ => None,
        };
        let gold = pinned.clone().unwrap_or_else(|| head.clone());
        if pinned.is_none() {
            if let Some(why) = self.behind_the_tables(&gold)? {
                self.log(&format!(
                    "waiting: {why}; it bakes once its Gold is rebuilt"
                ));
                pipes::not_ready(&why);
                return Ok("waiting");
            }
        }
        if let Some(follows) = follow::follows(self.lane)? {
            if let Some(why) = self.behind(&follows, &gold)? {
                self.log(&format!(
                    "waiting: {why}; it bakes once that lane serves such a Gold"
                ));
                // Not ready, as a load whose input has not loaded: the lane's ready check fails and the
                // waiting tick (collect.waiting_load_cron) asks again until the followed lane serves it.
                pipes::not_ready(&why);
                return Ok("waiting");
            }
        }

        // A first 시도 that held is of the Gold it was baked from alone.
        let under_way = earlier
            .as_ref()
            .filter(|earlier| earlier.gold_iceberg_snapshot_id == gold);
        let first = plan::takeover_first(&served, under_way, &self.prefixes)?;
        if let Some(first) = &first {
            self.log(&format!(
                "the takeover from {} bakes {first:?} alone first; it bakes the rest and publishes only when first_sido_held holds",
                served.switched_from()
            ));
        }
        let prefixes = first.as_deref().unwrap_or(&self.prefixes);
        let full = plan::full_before_change_set(
            &served,
            pinned.as_deref(),
            &head,
            self.forced.as_deref(),
            rebuild,
        );
        let (mode, reason, change, delta) = match full {
            Some(reason) => (Mode::Full, reason, None, None),
            None => self.by_change_sets(&served, &gold)?,
        };
        let reflected = served.reflected.as_deref().unwrap_or("-");
        self.log(&format!(
            "Gold snapshot {gold} (reflected: {reflected}): {} — {reason}",
            mode.word()
        ));
        ensure!(
            prefixes.is_empty() || mode == Mode::Full,
            "refused: the run names PREFIXES {:?}, which limit a full bake, and this run would {}; nothing was baked or published",
            prefixes,
            mode.word()
        );
        if mode == Mode::Reflect {
            let delta = delta.context("a reflect has a change set")?;
            let mut env = vec![
                (self.env("CONFIRM_PACK_PUBLISH"), OsString::from("true")),
                (
                    self.env("EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID"),
                    gold.clone().into(),
                ),
            ];
            env.extend(self.change_paths(&delta)?);
            self.publish(env, &gold, findings)?;
            findings.served_snapshot = Some(gold.clone());
            self.log(&format!(
                "published: the served packs now reflect Gold snapshot {gold}; nothing was baked"
            ));
            self.retire()?;
            return Ok("changed");
        }

        let target = plan::target(earlier.as_ref(), &gold, mode, &served);
        let progress = Progress {
            gold_iceberg_snapshot_id: gold.clone(),
            mode: mode.word().to_owned(),
            base_generation: served.base,
            target,
            // Until the first 시도 held: a run cut inside it leaves the next run to judge it.
            refused_incomplete: first.is_some(),
        };
        write_json(&progress_path, &serde_json::to_value(&progress)?)?;
        let (run, generation) = match mode {
            Mode::Full => (
                self.state.join(format!("runs/{gold}-packs-g{target}")),
                target,
            ),
            _ => (
                self.state
                    .join(format!("runs/{gold}-packs-g{}p{target}", served.base)),
                served.base,
            ),
        };
        let summaries = run.join("summaries");
        std::fs::create_dir_all(&summaries)?;
        let mut export_env = vec![
            (self.env("CONFIRM_PACK_EXPORT"), OsString::from("true")),
            (
                self.env("EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID"),
                gold.clone().into(),
            ),
            (self.env("MAX_CONCURRENCY"), MAX_CONCURRENCY.into()),
            (self.env("PACK_PROGRESS_DIR"), run.join("dongs").into()),
            (self.env("PACK_PROGRESS_BUILD"), own_build()?.into()),
        ];
        std::fs::create_dir_all(run.join("dongs"))?;
        let (plan_path, queue) = match mode {
            Mode::Full => {
                export_env.push((self.env("PACK_GENERATION"), generation.to_string().into()));
                let plan_path = run.join(SHARD_PLAN);
                let queue = if plan_path.is_file() {
                    lines(&plan_path)?
                } else {
                    plan::cover(prefixes)
                };
                plan::holds(&queue, prefixes)?;
                (Some(plan_path), queue)
            }
            _ => {
                let delta = delta.as_ref().context("a patch has a change set")?;
                for (_, name) in self.change_files()? {
                    std::fs::copy(delta.join(&name), run.join(&name))?;
                }
                export_env.push((self.env("TARGET_PATCH"), target.to_string().into()));
                export_env.push((
                    self.env("PNU_ALLOWLIST_PATH"),
                    run.join("upserts.txt").into(),
                ));
                export_env.push((self.env("DELETE_LIST_PATH"), run.join("deletes.txt").into()));
                export_env.extend(self.change_paths(&run)?);
                // The scan keeps only the change set's rows.
                (None, vec!["all".to_owned()])
            }
        };
        self.log(&format!(
            "baking Gold snapshot {gold} into section packs {} (highest generation holding packs: {})",
            if mode == Mode::Full { format!("generation {target}") } else { format!("patch {target}") },
            served.highest_listed
        ));
        let baked = plan::bake_shards(
            queue,
            prefixes,
            first.is_some(),
            |shards| {
                plan_path
                    .as_ref()
                    .map_or(Ok(()), |path| write_lines(path, shards.iter()))
            },
            |prefix| {
                let summary = summaries.join(format!("shard-{prefix}.json"));
                if summary.is_file() {
                    return Ok(Shard::Baked);
                }
                let shard =
                    self.export_shard(&run, prefix, &summary, &export_env, &progress_path)?;
                self.log(&match &shard {
                    Shard::Baked => format!("shard {prefix} baked"),
                    Shard::Split(children) => format!(
                        "shard {prefix} holds more rows than one run may keep; splitting it into {}",
                        children.join(",")
                    ),
                });
                Ok(shard)
            },
            |done, deferred| {
                let limited = (gold.as_str(), generation, prefixes);
                let held = self.limited(limited, &summaries, (done, deferred), findings)?;
                if !held {
                    // No bake under way: the next run bakes the first 시도 again, in a new generation.
                    std::fs::remove_file(&progress_path)?;
                } else if first.is_some() {
                    let under_way = Progress {
                        refused_incomplete: false,
                        ..progress.clone()
                    };
                    write_json(&progress_path, &serde_json::to_value(under_way)?)?;
                }
                Ok(held)
            },
        )?;
        let Some(done) = baked else {
            return Ok("unchanged");
        };
        let shards = done
            .iter()
            .map(|prefix| {
                Ok((
                    prefix.clone(),
                    read_json(
                        &summaries.join(format!("shard-{prefix}.json")),
                        "a shard's summary",
                    )?,
                ))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let bake = Bake {
            gold: &gold,
            mode,
            generation,
            target,
            change,
        };
        let (documents, tombstones) = match plan::complete(bake, &shards) {
            Ok(counts) => counts,
            Err(error) => {
                write_json(
                    &progress_path,
                    &serde_json::to_value(Progress {
                        refused_incomplete: true,
                        ..progress
                    })?,
                )?;
                bail!("refused to publish: {error:#}");
            }
        };
        let mut publish_env = vec![
            (self.env("CONFIRM_PACK_PUBLISH"), OsString::from("true")),
            (self.env("PACK_SUMMARY_DIR"), summaries.clone().into()),
            (
                self.env("EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID"),
                gold.clone().into(),
            ),
        ];
        if mode != Mode::Full {
            publish_env.extend(self.change_paths(&run)?);
        }
        self.every_number_answers(&served, &gold)?;
        self.log(&format!(
            "complete: {documents} documents and {tombstones} tombstones; publishing"
        ));
        self.publish(publish_env, &gold, findings)?;
        findings.served_snapshot = Some(gold.clone());
        let withheld: Vec<String> = shards
            .iter()
            .flat_map(|(_, summary)| summary["withheld"].as_array().cloned().unwrap_or_default())
            .filter_map(|document| document["key"].as_str().map(str::to_owned))
            .collect();
        // What a cut run would resume is published: none of it is kept.
        std::fs::remove_file(&progress_path).ok();
        std::fs::remove_dir_all(self.state.join("runs")).ok();
        self.log(&format!(
            "published {documents} documents, {tombstones} tombstones from Gold snapshot {gold}"
        ));
        self.retire()?;
        ensure!(
            withheld.is_empty(),
            "WITHHELD: {} documents answer only that they are withheld; the rest is published ({})",
            withheld.len(),
            withheld
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(" ")
        );
        Ok("changed")
    }

    /// The end of the shards inside the run's PREFIXES: what they baked and compared, and nothing
    /// published, with the `first_sido_held` verdict on them in `findings`. When it holds, the
    /// `deferred` shards are baked into the same generation and the whole is published: by this run
    /// for a takeover's first 시도, by the next one for a run that names its own PREFIXES.
    fn limited(
        &self,
        (gold, generation, prefixes): (&str, u64, &[String]),
        summaries: &Path,
        (done, deferred): (&[String], &[String]),
        findings: &mut pipes::Findings,
    ) -> anyhow::Result<bool> {
        let mut documents = 0;
        let mut withheld = 0;
        for prefix in done {
            let summary = read_json(
                &summaries.join(format!("shard-{prefix}.json")),
                "a shard's summary",
            )?;
            documents += summary["exported_row_count"].as_u64().unwrap_or(0);
            withheld += summary["withheld"].as_array().map_or(0, Vec::len);
        }
        let held = plan::first_sido_held(documents, withheld);
        findings.first_sido = Some(pipes::FirstSido {
            prefixes: prefixes.to_vec(),
            shards: u64::try_from(done.len())?,
            documents,
            withheld: u64::try_from(withheld)?,
            held,
        });
        self.log(&format!(
            "baked shards {} of generation {generation} from Gold snapshot {gold}: {documents} documents; not published, limited to PREFIXES {:?}; {}",
            done.join(","),
            prefixes,
            if held {
                format!("first_sido_held passes, so the other {} shards go into the same generation and it is published whole", deferred.len())
            } else {
                format!("first_sido_held fails ({withheld} withheld), so nothing more is baked and the next run bakes these shards again")
            }
        ));
        Ok(held)
    }

    /// Why the lane may not bake `gold` yet: it was built from older places, or holds a sale closed since
    /// (which may stand at a place no one closed); `None` when it may.
    fn behind_the_tables(&self, gold: &str) -> anyhow::Result<Option<String>> {
        if let Some(why) = self.behind_the_places(gold)? {
            return Ok(Some(why));
        }
        Ok(self
            .left_out(gold)?
            .filter(|left_out| left_out.through < left_out.last)
            .map(|_| format!("Gold {gold} was built before the last closing")))
    }

    /// Which closings `gold` leaves out; `None` for a lane whose documents hold no sale.
    fn left_out(&self, gold: &str) -> anyhow::Result<Option<closings_left_out::LeftOut>> {
        block_on(closings_left_out::left_out(
            self.lane,
            gold.parse()?,
            &self.work.join("closings"),
        ))
    }

    /// Why the lane may not bake `gold` yet, when it was built from an older place release than the
    /// one served now; `None` when it may.
    fn behind_the_places(&self, gold: &str) -> anyhow::Result<Option<String>> {
        let own_table = self.lane.gold().table_name;
        block_on(async {
            let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
            let releases = history(&catalog, GOLD_PLACE_ID_REGISTRY.table_name).await?;
            // The run writes into the edition of the release it found at its start, so it bakes no Gold of another.
            let last = follow::last_release(&releases)?;
            if let Some((_, release)) = self
                .edition
                .as_ref()
                .filter(|(_, release)| *release != last)
            {
                return Ok(Some(format!(
                    "{own_table} {gold} is of the places released at {last}, after this run started with those of {release}"
                )));
            }
            let at = gold.parse()?;
            let pins = pins_at(&past_of(&catalog, own_table, at).await?, at)?;
            let why = match (
                numbers::table(self.lane)?,
                follow::older_places(&releases, &pins)?,
            ) {
                (Some(numbers), None) if !pins.contains_key(numbers.table_name.as_str()) => {
                    Some(format!("was built before it read {}", numbers.table_name))
                }
                (_, older) => older,
            };
            Ok(why.map(|why| format!("{own_table} {gold} {why}")))
        })
    }

    /// Why the lane may not bake `gold` yet, when the lane it follows serves no Gold built from the
    /// same snapshots of the inputs both read; `None` when it may.
    fn behind(&self, follows: &follow::Follows, gold: &str) -> anyhow::Result<Option<String>> {
        let followed = follows.lane;
        let state_path = self.work.join(format!("{}-state.json", followed.name()));
        self.step(
            &format!("show-{}-by-pnu-serving-state", followed.name()),
            &[
                (
                    foundation_shared_kernel::settings::names::BY_PNU_SERVING_STATE_PATH.to_owned(),
                    state_path.clone().into(),
                ),
                (followed.env("OUTPUT_STORAGE_DRIVER"), STORAGE_DRIVER.into()),
                (
                    followed.env(MANIFEST_KEY),
                    self.manifest_of(followed)?.into(),
                ),
            ]
            .into_iter()
            .chain(follow::reader_as_store_keys()?)
            .collect::<Vec<_>>(),
            &format!("{}-state", followed.name()),
        )?;
        let served = match plan::served(&read_json(&state_path, "the lane's state")?)? {
            LaneState::NotCutOver { .. } => {
                return Ok(Some(format!(
                    "the {} lane it follows serves nothing yet",
                    followed.name()
                )))
            }
            LaneState::Serves(served) => *served,
        };
        let table = followed.gold().table_name;
        if served.served_gold_table.as_deref() != Some(table.as_str()) {
            return Ok(Some(format!(
                "the {} lane it follows serves {}, not {table}",
                followed.name(),
                served.served_gold_table.as_deref().unwrap_or("-")
            )));
        }
        let Some(theirs) = served.reflected else {
            return Ok(Some(format!(
                "the {} lane it follows serves no {table} snapshot",
                followed.name()
            )));
        };
        let own_table = self.lane.gold().table_name;
        let differ = block_on(async {
            let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
            let (own, served) = (gold.parse()?, theirs.parse()?);
            let mine = pins_at(&past_of(&catalog, own_table, own).await?, own)?;
            let theirs_pins = pins_at(&past_of(&catalog, table, served).await?, served)?;
            follow::differing(&follows.inputs, &mine, &theirs_pins)
        })?;
        Ok((!differ.is_empty()).then(|| {
            format!(
                "{table} {theirs}, which the {} lane serves, was built from other snapshots of {} than {own_table} {gold}",
                followed.name(),
                differ.join(", ")
            )
        }))
    }

    /// The document schemas an earlier full bake's shards were baked with.
    fn baked_schemas(&self, earlier: &Progress) -> anyhow::Result<BTreeSet<String>> {
        let summaries = self.state.join(format!(
            "runs/{}-packs-g{}/summaries",
            earlier.gold_iceberg_snapshot_id, earlier.target
        ));
        let mut schemas = BTreeSet::new();
        if summaries.is_dir() {
            for entry in std::fs::read_dir(&summaries)? {
                let path = entry?.path();
                let shard = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                if shard.starts_with("shard-") && shard.ends_with(".json") {
                    if let Some(schema) =
                        read_json(&path, "a shard's summary")?["document_schema_version"].as_str()
                    {
                        schemas.insert(schema.to_owned());
                    }
                }
            }
        }
        Ok(schemas)
    }

    /// How a bake of `gold` over what is served goes, by what changed since: the lane's own rows, and
    /// for a lane of an index the numbers it answers. With it the rows changed and the folder of the
    /// lists, when it is not whole.
    fn by_change_sets(
        &self,
        served: &Served,
        gold: &str,
    ) -> anyhow::Result<(Mode, String, Option<Change>, Option<PathBuf>)> {
        let reflected = served.reflected.clone().unwrap_or_default();
        let mut tables = vec![(
            "",
            served.lane_gold_table.as_str(),
            reflected,
            gold.to_owned(),
        )];
        if let Some(table) = numbers::table(self.lane)? {
            let Some(before) = self.numbers_of(served.reflected.as_deref())? else {
                return Ok((
                    Mode::Full,
                    format!("the served packs were baked before {}", table.table_name),
                    None,
                    None,
                ));
            };
            let now = self
                .numbers_of(Some(gold))?
                .with_context(|| format!("Gold snapshot {gold} pins no {}", table.table_name))?;
            tables.push((
                NUMBERS,
                table.table_name.as_str(),
                before.to_string(),
                now.to_string(),
            ));
        }
        let delta = self.work.join(format!("{gold}-delta"));
        std::fs::create_dir_all(&delta)?;
        let mut changes = Vec::new();
        for (files, table, before, now) in tables {
            self.change_set(served, (table, &before, &now), &delta, files)?;
            let summary = read_json(
                &delta.join(format!("{files}change-set.json")),
                "the change set",
            )?;
            match plan::change_set(&summary, served, (&before, &now))
                .with_context(|| format!("the change set of {table}"))?
            {
                ChangeSet::ExplainedFull(evidence) => {
                    return Ok((
                        Mode::Full,
                        format!("the change set of {table} is more than max_delta_fraction {} of the table, explained: {evidence}; a full bake is cheaper past the break-even", served.max_delta_fraction),
                        None,
                        None,
                    ))
                }
                ChangeSet::Delta(change) => changes.push(change),
            }
        }
        let (mode, reason) =
            plan::after_change_set(served, changes[0], changes.get(1).copied(), gold);
        Ok((mode, reason, Some(changes[0]), Some(delta)))
    }

    /// The numbers the Gold snapshot `gold` of this lane pins; `None` for one built before them.
    fn numbers_of(&self, gold: Option<&str>) -> anyhow::Result<Option<i64>> {
        let Some(gold) = gold else { return Ok(None) };
        block_on(async {
            let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
            numbers::pinned_by(&catalog, self.lane, gold).await
        })
    }

    /// The files of a change set, each under the setting the export and the publish read it by.
    fn change_files(&self) -> anyhow::Result<Vec<(String, String)>> {
        let mut files = Vec::new();
        let index = numbers::table(self.lane)?.map(|_| ("INDEX_", NUMBERS));
        for (setting, prefix) in [("", "")].into_iter().chain(index) {
            for (name, file) in [
                ("CHANGE_SET_SUMMARY_PATH", "change-set.json"),
                ("UPSERT_LIST_PATH", "upserts.txt"),
                ("DELETE_LIST_PATH", "deletes.txt"),
            ] {
                files.push((
                    self.env(&format!("{setting}{name}")),
                    format!("{prefix}{file}"),
                ));
            }
        }
        Ok(files)
    }

    /// [`Lane::change_files`] in the folder `at`, as a step's settings.
    fn change_paths(&self, at: &Path) -> anyhow::Result<Vec<(String, OsString)>> {
        Ok(self
            .change_files()?
            .into_iter()
            .map(|(setting, file)| (setting, at.join(file).into()))
            .collect())
    }

    /// `check-parcel-numbers` over a bundle of `gold` about to be published, for a lane of an index:
    /// an error when it would leave a number unanswered. Held against the numbers of the bundle served now, but for a
    /// takeover, whose packs are of another table or format.
    fn every_number_answers(&self, served: &Served, gold: &str) -> anyhow::Result<()> {
        let Some(table) = numbers::table(self.lane)? else {
            return Ok(());
        };
        let numbers = |gold: &str| -> anyhow::Result<OsString> {
            let at = self.numbers_of(Some(gold))?;
            let at =
                at.with_context(|| format!("Gold snapshot {gold} pins no {}", table.table_name))?;
            Ok(at.to_string().into())
        };
        let set = |name: &str| format!("{}{name}", crate::parcel_number_gate::PREFIX);
        let mut env = vec![
            (set("GOLD_TABLE"), served.lane_gold_table.clone().into()),
            (set("GOLD_SNAPSHOT_ID"), gold.into()),
            (set("NUMBERS_SNAPSHOT_ID"), numbers(gold)?),
            (set("SUMMARY"), self.work.join("numbers.json").into()),
        ];
        if let Some(reflected) = served.reflected.as_deref().filter(|_| !served.takeover()) {
            env.push((set("SERVED_SNAPSHOT_ID"), numbers(reflected)?));
        }
        self.step("check-parcel-numbers", &env, "numbers")
    }

    /// The change set of `table` from the snapshot `before` to `now`, its files named `files...`.
    fn change_set(
        &self,
        served: &Served,
        (table, before, now): (&str, &str, &str),
        delta: &Path,
        files: &str,
    ) -> anyhow::Result<()> {
        let set = |name: &str| format!("FOUNDATION_PLATFORM_GOLD_VERSIONS_CHANGE_SET_{name}");
        let file = |name: &str| OsString::from(delta.join(format!("{files}{name}")));
        let mut env = vec![
            (set("TABLE"), table.into()),
            (set("BASELINE_SNAPSHOT_ID"), before.into()),
            (set("CURRENT_SNAPSHOT_ID"), now.into()),
            (
                set("MAX_DELTA_FRACTION"),
                served.max_delta_fraction.to_string().into(),
            ),
            (set("SUMMARY"), file("change-set.json")),
            (set("UPSERTS"), file("upserts.txt")),
            (set("DELETES"), file("deletes.txt")),
        ];
        // The documents' schema explains a change of the lane's own rows alone.
        if let Some(revision) = served
            .document_schema_revision()
            .filter(|_| table == served.lane_gold_table)
        {
            env.push((set("DOCUMENT_SCHEMA_REVISION"), revision.into()));
        }
        self.step(
            "export-gold-versions-change-set",
            &env,
            &format!("{files}change-set"),
        )
    }

    /// One shard to its summary, with the host's retries: a shard over the row cap splits, an
    /// expired pin or packs another run wrote end the run and start the next above them.
    fn export_shard(
        &self,
        run: &Path,
        prefix: &str,
        summary: &Path,
        export_env: &[(String, OsString)],
        progress: &Path,
    ) -> anyhow::Result<Shard> {
        let partial = summary.with_extension("json.partial");
        for attempt in 1..=ATTEMPTS {
            let log = run.join(format!("shard-{prefix}.attempt-{attempt}.log"));
            let mut env = export_env.to_vec();
            if prefix != "all" {
                env.push((self.env("PNU_PREFIX"), prefix.into()));
            }
            env.push((self.env("PACK_SUMMARY_PATH"), partial.clone().into()));
            let code = self.child(
                &format!("export-{}-by-pnu-section-packs", self.lane.name()),
                &env,
                &log,
            )?;
            if code == 0 {
                std::fs::rename(&partial, summary)?;
                return Ok(Shard::Baked);
            }
            std::fs::remove_file(&partial).ok();
            let text = std::fs::read_to_string(&log).unwrap_or_default();
            print_tail(&log, 5);
            for (marker, why) in [
                ("no longer holds snapshot", "Gold no longer holds the snapshot this bake is pinned to (expired); the next run starts over from the current snapshot"),
                ("holds packs of Gold snapshot", "the target already holds packs of another Gold snapshot; the next run starts above it"),
            ] {
                if text.contains(marker) {
                    std::fs::remove_file(progress).ok();
                    bail!("shard {prefix}: {why}; nothing was published");
                }
            }
            if text.contains("shard the run with") {
                let children = plan::shard_children(prefix).with_context(|| {
                    format!("shard {prefix} is at full PNU length and still too large")
                })?;
                return Ok(Shard::Split(children));
            }
            ensure!(
                code != EXPORT_REFUSED,
                "shard {prefix} refused its inputs (exit {code}); a retry refuses again, nothing was published"
            );
            self.log(&format!("shard {prefix} attempt {attempt}/{ATTEMPTS} failed (exit {code}); resuming in {RETRY_SECONDS}s"));
            std::thread::sleep(std::time::Duration::from_secs(RETRY_SECONDS));
        }
        bail!("shard {prefix} did not bake in {ATTEMPTS} attempts; nothing was published")
    }

    /// The publish, and what it warmed: right after the switch the publish reads every served unit
    /// through the live hostname and reports it here, for the
    /// `heads_warm` check. A report it could not write leaves the counts as they were.
    ///
    /// The list it writes says up to which closing its documents leave every closed sale out, and the doors open what
    /// those sales had closed.
    fn publish(
        &self,
        mut env: Vec<(String, OsString)>,
        gold: &str,
        findings: &mut pipes::Findings,
    ) -> anyhow::Result<()> {
        let report = self.work.join("warm-report.json");
        if let Some(left_out) = self.left_out(gold)? {
            env.push((
                self.env("CLOSED_REVISION"),
                left_out.through.to_string().into(),
            ));
        }
        env.push((self.env("PACK_WARM_REPORT_PATH"), report.clone().into()));
        self.step(
            &format!("publish-{}-by-pnu-section-packs", self.lane.name()),
            &env,
            "publish",
        )?;
        if let Ok(warmed) = read_json(&report, "the warm report") {
            findings.heads_warmed = warmed["heads_warmed"].as_u64();
            findings.heads_unwarmed = warmed["heads_unwarmed"].as_u64();
            // The check holds counts alone, and the publish says these below the level the log keeps.
            for failure in warmed["failures"].as_array().into_iter().flatten() {
                println!("not warmed: {failure}");
            }
        }
        Ok(())
    }

    /// `verify-<lane>-served-against-gold` of the 시도 `sido`: its report, whatever it found. The
    /// `served_matches_gold` check judges it; a run that wrote no report failed for another reason.
    fn verify(&self, sido: &str) -> anyhow::Result<pipes::ServedVsGold> {
        let report = self.work.join("served-vs-gold.json");
        let subcommand = format!("verify-{}-served-against-gold", self.lane.name());
        // What the hostname answers from, whichever edition is being built.
        let in_service = match &self.edition {
            Some((file, _)) => file.in_service.documents(self.lane)?,
            None => by_pnu::manifest_key(self.lane)?.to_owned(),
        };
        let env = [
            (self.env("PNU_PREFIX"), sido.into()),
            (self.env("VERIFY_REPORT_PATH"), report.clone().into()),
            (self.env(MANIFEST_KEY), in_service.into()),
        ];
        let code = self.child(&subcommand, &env, &self.work.join("verify.log"))?;
        print_tail(
            &self.work.join("verify.log"),
            if code == 0 { 3 } else { 20 },
        );
        let bytes = std::fs::read(&report)
            .with_context(|| format!("{subcommand} wrote no report (exit {code})"))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// The lane's superseded generations, retired as the host's `all` run did after its lanes.
    fn retire(&self) -> anyhow::Result<()> {
        self.step(
            &format!("retire-{}-superseded-pack-generations", self.lane.name()),
            &[(self.env("PACK_RETIRE_EXECUTE"), "true".into())],
            "retire",
        )
    }

    /// A step that must succeed, its log in the run's folder and its tail in the run's output.
    fn step(&self, subcommand: &str, env: &[(String, OsString)], name: &str) -> anyhow::Result<()> {
        let log = self.work.join(format!("{name}.log"));
        let code = self.child(subcommand, env, &log)?;
        print_tail(&log, if code == 0 { 3 } else { 20 });
        ensure!(code == 0, "{subcommand} failed (exit {code})");
        Ok(())
    }

    /// The running publisher's `subcommand` with `env` over this run's environment, the lane's store
    /// driver and the manifest of the edition it bakes, its output into `log`: its exit code. Every
    /// step starts here, so none runs without them. A step sees no Pipes bootstrap: only this command
    /// reports to Dagster.
    fn child(
        &self,
        subcommand: &str,
        env: &[(String, OsString)],
        log: &Path,
    ) -> anyhow::Result<i32> {
        let file = File::create(log).with_context(|| format!("cannot write {}", log.display()))?;
        let mut command =
            Command::new(std::env::current_exe().context("cannot locate the running publisher")?);
        command
            .arg(subcommand)
            .env(self.env(MANIFEST_KEY), self.manifest_of(self.lane)?)
            .envs(env.iter().map(|(name, value)| (name, value)))
            .env(&self.driver.0, &self.driver.1)
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(file);
        for name in pipes::BOOTSTRAP_ENV {
            command.env_remove(name);
        }
        if let Some((name, tokens)) = block_on(self.tokens.env()) {
            command.env(name, tokens);
        }
        let status = command
            .status()
            .with_context(|| format!("cannot start {subcommand}"))?;
        Ok(status.code().unwrap_or(-1))
    }
}

fn print_tail(log: &Path, lines: usize) {
    let Ok(file) = File::open(log) else { return };
    let all: Vec<String> = BufReader::new(file).lines().map_while(Result::ok).collect();
    for line in &all[all.len().saturating_sub(lines)..] {
        println!("  {line}");
    }
}

/// The sha256 of the running publisher: an export's dong progress is resumed only by the same build.
fn own_build() -> anyhow::Result<String> {
    let bytes = std::fs::read(std::env::current_exe()?)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn lines(path: &Path) -> anyhow::Result<Vec<String>> {
    Ok(std::fs::read_to_string(path)?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

fn write_lines<'a>(path: &Path, lines: impl Iterator<Item = &'a String>) -> anyhow::Result<()> {
    let next = path.with_extension("next");
    std::fs::write(
        &next,
        lines.map(|line| format!("{line}\n")).collect::<String>(),
    )?;
    std::fs::rename(next, path)?;
    Ok(())
}

fn write_json(path: &Path, value: &Value) -> anyhow::Result<()> {
    let next = path.with_extension("next");
    std::fs::write(&next, format!("{value}\n"))?;
    std::fs::rename(next, path)?;
    Ok(())
}
