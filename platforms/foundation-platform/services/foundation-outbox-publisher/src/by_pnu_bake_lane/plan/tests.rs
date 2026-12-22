use std::collections::BTreeSet;

use serde_json::{json, Value};

use super::{
    after_change_set, bake_shards, change_set, complete, cover, edition_barrier, first_sido_held,
    full_before_change_set, holds, pinned, prefixes, served, shard_children, shard_valid,
    takeover_first, target, within, Bake, Change, ChangeSet, LaneState, Mode, Progress, Schemas,
    Served, Shard, FIRST_SHARDS,
};

fn state() -> Value {
    json!({
        "schema_version": "foundation-platform.by_pnu_serving_state.v2",
        "cut_over": true,
        "gold_iceberg_snapshot_id": "900",
        "gold_table": "gold.synthetic_kind_versions",
        "document_schema_version": "synthetic.v2",
        "published": {"gold_table": "gold.synthetic_kind_versions"},
        "policy": {"max_patches": 10, "max_cumulative_change_ratio": 0.25, "max_delta_fraction": 0.5},
        "section_packs": {
            "reflected_gold_iceberg_snapshot_id": "800",
            "document_schema_version": "synthetic.v2",
            "document_count": 1000,
            "newest_patch": 3,
            "max_live_patches": 3,
            "cumulative_changes": 40,
            "sections": [{"generation": 4}, {"generation": 5}],
            "generations_with_packs": [4, 5],
            "patches_with_packs": [1, 2, 3],
        },
    })
}

fn lane() -> Served {
    match served(&state()).expect("a pack lane's state") {
        LaneState::Serves(served) => *served,
        LaneState::NotCutOver { .. } => panic!("cut over"),
    }
}

#[test]
fn the_served_packs_are_read_as_the_host_script_read_them() {
    let served = lane();
    assert_eq!(served.gold.as_deref(), Some("900"));
    assert_eq!(served.reflected.as_deref(), Some("800"));
    assert_eq!(
        (served.base, served.base_objects, served.live_patches),
        (5, 1000, 3)
    );
    assert_eq!((served.highest_listed, served.highest_patch_listed), (5, 3));
    assert_eq!(served.schemas, Schemas::Same);
    assert!(!served.takeover());
}

/// The hold of a rolled-back lane, which its bake waits on.
#[test]
fn a_held_lane_says_why() {
    assert_eq!(lane().held, None);
    let mut held = state();
    held["held"] = json!("held since a rollback");
    let Ok(LaneState::Serves(served)) = served(&held) else {
        panic!("a pack lane's state");
    };
    assert_eq!(served.held.as_deref(), Some("held since a rollback"));
}

/// A lane whose document schema neither grew nor was revised gives its change set no revision at
/// all: the export refuses a blank setting (W137b's #2112), which failed six bakes on 2026-12-10.
#[test]
fn a_change_set_without_a_revision_is_given_none() {
    let mut served = lane();
    assert_eq!(served.document_schema_revision(), None);
    served.schemas = Schemas::Expands;
    assert!(served.document_schema_revision().is_some());
}

#[test]
fn a_lane_not_cut_over_and_an_objects_lane_are_not_baked_here() {
    let mut waiting = state();
    waiting["cut_over"] = json!(false);
    assert_eq!(
        served(&waiting).ok(),
        Some(LaneState::NotCutOver {
            gold: Some("900".to_owned())
        })
    );
    waiting["gold_iceberg_snapshot_id"] = Value::Null;
    assert_eq!(
        served(&waiting).ok(),
        Some(LaneState::NotCutOver { gold: None })
    );
    let mut objects = state();
    objects["section_packs"] = Value::Null;
    assert!(served(&objects).is_err());
    let mut other = state();
    other["schema_version"] = json!("foundation-platform.by_pnu_serving_state.v1");
    assert!(served(&other).is_err());
}

#[test]
fn packs_of_the_replaced_table_are_a_takeover_baked_whole() {
    let mut taken = state();
    taken["section_packs"]["gold_table"] = json!("gold.synthetic_kind");
    let LaneState::Serves(served) = served(&taken).expect("state") else {
        panic!("cut over")
    };
    assert!(served.takeover());
    let reason = full_before_change_set(&served, None, "900", None, None).expect("full");
    assert!(reason.contains("takeover"), "{reason}");
}

/// Packs of a pack format the release no longer reads are switched as a takeover is.
///
/// One whole generation, its first 시도 alone first, no person starting it.
#[test]
fn packs_of_another_format_are_switched_as_a_takeover_is() -> anyhow::Result<()> {
    let mut old = state();
    old["section_packs"]["gold_table"] = json!("gold.synthetic_kind_versions");
    old["section_packs"]["format_switch"] = json!(true);
    let LaneState::Serves(served) = served(&old)? else {
        panic!("cut over")
    };
    assert!(served.takeover());
    assert_eq!(served.switched_from(), "the served pack format");
    let reason = full_before_change_set(&served, None, "900", None, None).expect("full");
    assert!(reason.contains("pack format"), "{reason}");
    assert!(takeover_first(&served, None, &[])?.is_some());
    Ok(())
}

/// A takeover's run whose first 시도 `held`: the shards baked in order, what is published, and the last plan kept.
fn takeover_run(held: bool) -> anyhow::Result<(Vec<String>, Option<Vec<String>>, Vec<String>)> {
    let first = ["99".to_owned()];
    let (mut baked, mut kept) = (Vec::new(), Vec::new());
    let published = bake_shards(
        cover(&first),
        &first,
        true,
        |plan| {
            kept = plan.to_vec();
            Ok(())
        },
        |shard| {
            baked.push(shard.to_owned());
            // One shard of the rest is too large for one run.
            Ok(if shard == "1" {
                Shard::Split(vec!["11".to_owned(), "12".to_owned()])
            } else {
                Shard::Baked
            })
        },
        |done, deferred| {
            assert_eq!(done, first, "judged on the first 시도 alone");
            assert!(!deferred.is_empty());
            Ok(held)
        },
    )?;
    Ok((baked, published, kept))
}

#[test]
fn a_takeover_whose_first_sido_fails_publishes_nothing_and_bakes_no_more() -> anyhow::Result<()> {
    let (baked, published, kept) = takeover_run(false)?;
    assert_eq!(baked, ["99"]);
    assert_eq!(published, None);
    // The plan kept still covers the country: the next run judges the first 시도 again.
    holds(&kept, &["99".to_owned()])
}

#[test]
fn a_takeover_whose_first_sido_holds_publishes_the_rest_in_the_same_run() -> anyhow::Result<()> {
    let (baked, published, kept) = takeover_run(true)?;
    assert_eq!(baked[0], "99");
    let published = published.expect("the whole is published");
    let whole: BTreeSet<String> = cover(&["99".to_owned()])
        .into_iter()
        .filter(|shard| shard != "1")
        .chain(["11".to_owned(), "12".to_owned()])
        .collect();
    assert_eq!(published.iter().cloned().collect::<BTreeSet<_>>(), whole);
    assert_eq!(published.len(), whole.len(), "no shard twice");
    assert_eq!(kept, published);
    Ok(())
}

#[test]
fn a_run_that_names_its_own_prefixes_publishes_nothing_even_when_they_hold() -> anyhow::Result<()> {
    let own = ["99".to_owned()];
    let published = bake_shards(
        cover(&own),
        &own,
        false,
        |_| Ok(()),
        |_| Ok(Shard::Baked),
        |_, _| Ok(true),
    )?;
    assert_eq!(published, None);
    Ok(())
}

#[test]
fn a_takeover_bakes_one_sido_alone_until_it_held_and_a_cut_run_judges_it_again(
) -> anyhow::Result<()> {
    let mut taken = state();
    taken["section_packs"]["gold_table"] = json!("gold.synthetic_kind");
    let LaneState::Serves(served) = served(&taken).expect("state") else {
        panic!("cut over")
    };
    // The run the sensor starts meets the takeover with nothing under way: it bakes the contract's
    // one 시도 alone, no person starting it.
    let first = takeover_first(&served, None, &[])?.expect("one 시도 first");
    assert_eq!(first.len(), 1);
    assert!(shard_valid(&first[0]), "{first:?}");
    // A run that names its own PREFIXES bakes those.
    assert_eq!(takeover_first(&served, None, &["99".to_owned()])?, None);
    // A run cut after the first 시도 held resumes the rest.
    let under_way = Progress {
        gold_iceberg_snapshot_id: "900".to_owned(),
        mode: "full".to_owned(),
        base_generation: served.base,
        target: served.base + 1,
        refused_incomplete: false,
    };
    assert_eq!(takeover_first(&served, Some(&under_way), &[])?, None);
    // A run cut before it held is judged again: the first 시도 alone, in the generation it began.
    let refused = Progress {
        refused_incomplete: true,
        ..under_way.clone()
    };
    assert_eq!(
        takeover_first(&served, Some(&refused), &[])?,
        Some(first.clone())
    );
    let patch = Progress {
        mode: "patch".to_owned(),
        ..under_way
    };
    assert_eq!(takeover_first(&served, Some(&patch), &[])?, Some(first));
    // A lane that is no takeover bakes as asked.
    assert_eq!(takeover_first(&lane(), None, &[])?, None);
    // It holds when it baked documents and withheld none.
    assert!(first_sido_held(120, 0));
    assert!(!first_sido_held(0, 0));
    assert!(!first_sido_held(120, 2));
    Ok(())
}

#[test]
fn a_full_generation_is_chosen_for_the_host_script_s_reasons() {
    let served = lane();
    assert_eq!(
        full_before_change_set(&served, None, "900", None, None),
        None
    );
    assert!(
        full_before_change_set(&served, Some("850"), "900", None, None)
            .expect("pinned")
            .contains("pinned to Gold snapshot 850")
    );
    assert!(
        full_before_change_set(&served, None, "900", Some("rebuilt in Lakekeeper"), None)
            .expect("forced")
            .contains("rebuilt in Lakekeeper")
    );
    let code = "1111111111111111111111111111111111111111111111111111111111111111";
    assert!(
        full_before_change_set(&served, None, "900", None, Some(code))
            .expect("a code change")
            .contains(code)
    );
    let mut many = served.clone();
    many.live_patches = 10;
    assert!(full_before_change_set(&many, None, "900", None, None).is_some());
    let mut breaks = served;
    breaks.schemas = Schemas::Breaks;
    assert!(full_before_change_set(&breaks, None, "900", None, None).is_some());
}

#[test]
fn a_lost_baseline_or_an_unexplained_large_change_publishes_nothing() {
    let served = lane();
    let gone = json!({"verdict": "comparison_gone"});
    assert!(format!(
        "{:#}",
        change_set(&gone, &served, "900").err().expect("refused")
    )
    .contains("no_comparison_snapshot"));
    let large = json!({"verdict": "not_a_delta", "counts": {"changed": 900}});
    assert!(change_set(&large, &served, "900").is_err());
    let explained = json!({"verdict": "explained_full", "explained_by": {"edition": "promoted"}});
    assert!(matches!(
        change_set(&explained, &served, "900"),
        Ok(ChangeSet::ExplainedFull(_))
    ));
}

#[test]
fn a_delta_reflects_patches_or_goes_full_past_the_cumulative_ratio() {
    let served = lane();
    let change = |upserts, deletes| Change {
        upserts,
        deletes,
        new: 0,
    };
    assert_eq!(
        after_change_set(&served, change(0, 0), "900").0,
        Mode::Reflect
    );
    assert_eq!(
        after_change_set(&served, change(100, 10), "900").0,
        Mode::Patch
    );
    // 40 carried + 211 changes over 1000 documents is past 0.25.
    assert_eq!(
        after_change_set(&served, change(200, 11), "900").0,
        Mode::Full
    );
    let summary = json!({"verdict": "delta", "quality_metrics": {"upsert_count": 7, "delete_count": 2, "new_count": 1}});
    assert!(matches!(
        change_set(&summary, &served, "900"),
        Ok(ChangeSet::Delta(Change {
            upserts: 7,
            deletes: 2,
            new: 1
        }))
    ));
}

fn progress(gold: &str, mode: &str, base: u64, target: u64) -> Progress {
    Progress {
        gold_iceberg_snapshot_id: gold.to_owned(),
        mode: mode.to_owned(),
        base_generation: base,
        target,
        refused_incomplete: false,
    }
}

#[test]
fn a_cut_full_bake_of_an_older_snapshot_is_finished_first() {
    let schemas = BTreeSet::from(["synthetic.v2".to_owned()]);
    let earlier = progress("850", "full", 5, 6);
    assert_eq!(
        pinned(Some(&earlier), "900", 5, "synthetic.v2", &schemas).as_deref(),
        Some("850")
    );
    assert_eq!(
        pinned(Some(&earlier), "850", 5, "synthetic.v2", &schemas),
        None,
        "the same snapshot resumes"
    );
    assert_eq!(
        pinned(Some(&earlier), "900", 6, "synthetic.v2", &schemas),
        None,
        "the base moved"
    );
    let older = BTreeSet::from(["synthetic.v1".to_owned()]);
    assert_eq!(
        pinned(Some(&earlier), "900", 5, "synthetic.v2", &older),
        None,
        "another schema"
    );
    let refused = Progress {
        refused_incomplete: true,
        ..earlier
    };
    assert_eq!(
        pinned(Some(&refused), "900", 5, "synthetic.v2", &schemas),
        None
    );
}

#[test]
fn the_target_resumes_the_same_snapshot_and_otherwise_goes_above_every_listed_one() {
    let served = lane();
    assert_eq!(target(None, "900", Mode::Full, &served), (6, true));
    assert_eq!(target(None, "900", Mode::Patch, &served), (4, true));
    let earlier = progress("900", "full", 5, 7);
    assert_eq!(
        target(Some(&earlier), "900", Mode::Full, &served),
        (7, false)
    );
    // Another snapshot never writes into what an earlier run half wrote.
    assert_eq!(
        target(Some(&earlier), "950", Mode::Full, &served),
        (8, true)
    );
}

#[test]
fn shards_split_by_one_more_digit_up_to_a_whole_pnu_prefix() {
    assert!(shard_valid("all") && shard_valid("41") && !shard_valid("4a") && !shard_valid(""));
    assert_eq!(shard_children("all").expect("children").len(), 9);
    assert_eq!(shard_children("41").expect("children")[0], "410");
    assert_eq!(shard_children("1234567890"), None);
}

fn shard(
    prefix: Option<&str>,
    generation: Option<u64>,
    patch: Option<u64>,
    exported: u64,
    tombstones: u64,
) -> Value {
    json!({
        "gold_iceberg_snapshot_id": "900", "document_schema_version": "synthetic.v2",
        "generation": generation, "patch": patch, "pnu_prefix": prefix,
        "gold_record_count": 1000, "exported_row_count": exported, "tombstone_count": tombstones,
    })
}

#[test]
fn only_shards_that_hold_every_row_once_are_published() {
    let full = Bake {
        gold: "900",
        mode: Mode::Full,
        generation: 6,
        target: 6,
        change: None,
    };
    let halves = vec![
        ("1".to_owned(), shard(Some("1"), Some(6), None, 600, 0)),
        ("2".to_owned(), shard(Some("2"), Some(6), None, 400, 0)),
    ];
    assert_eq!(complete(full, &halves).expect("whole"), (1000, 0));
    assert!(complete(full, &halves[..1]).is_err(), "rows missing");
    let nested = vec![
        halves[0].clone(),
        ("11".to_owned(), shard(Some("11"), Some(6), None, 400, 0)),
    ];
    assert!(complete(full, &nested).is_err(), "overlap");
    let patch = Bake {
        gold: "900",
        mode: Mode::Patch,
        generation: 5,
        target: 4,
        change: Some(Change {
            upserts: 7,
            deletes: 2,
            new: 0,
        }),
    };
    let all = vec![("all".to_owned(), shard(None, None, Some(4), 7, 2))];
    assert_eq!(complete(patch, &all).expect("whole"), (7, 2));
    let short = vec![("all".to_owned(), shard(None, None, Some(4), 6, 2))];
    assert!(complete(patch, &short).is_err());
}

#[test]
fn the_edition_barrier_is_open_only_while_one_edition_was_ever_promoted() {
    assert!(edition_barrier(&json!({"promotions": [{"edition": "209906"}]})).is_ok());
    assert!(edition_barrier(
        &json!({"promotions": [{"edition": "209906"}, {"edition": "209909"}]})
    )
    .is_err());
    assert!(edition_barrier(&json!({})).is_err());
}

/// An attended run's first 시도: its shard first, then shards covering every other PNU once.
#[test]
fn a_run_limited_to_one_sido_bakes_it_first_and_leaves_a_whole_cover() -> anyhow::Result<()> {
    let first = prefixes(Some("30"))?;
    let shards = cover(&first);
    assert_eq!(shards[0], "30");
    assert!(shards.contains(&"31".to_owned()) && shards.contains(&"39".to_owned()));
    assert!(!shards.contains(&"3".to_owned()));
    assert!(shards.contains(&"1".to_owned()) && shards.contains(&"9".to_owned()));
    assert_eq!(
        shards.len(),
        1 + 9 + 8,
        "30, then 31..39 and 1,2,4..9 for the rest"
    );
    assert_eq!(cover(&[]), FIRST_SHARDS.map(str::to_owned).to_vec());
    assert!(within("301", &first) && !within("31", &first) && within("31", &[]));
    holds(&shards, &first)?;
    assert!(holds(&cover(&[]), &first).is_err());
    assert!(prefixes(Some("3,30")).is_err());
    assert!(prefixes(Some("all")).is_err());
    assert!(prefixes(None)?.is_empty());
    Ok(())
}
