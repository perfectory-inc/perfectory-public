use chrono::{DateTime, NaiveDate};

use super::*;

fn listed(id: &str, day: Option<u32>, bytes: u64, by_agent: bool) -> Listed {
    Listed {
        id: id.to_owned(),
        name: format!("{id}.zip"),
        uploaded: day.and_then(|day| NaiveDate::from_ymd_opt(2099, 1, day)),
        edition: String::new(),
        bytes,
        by_agent,
        once: false,
    }
}

#[tokio::test]
async fn a_plan_takes_what_one_run_may_and_reports_all_that_bronze_lacks() -> anyhow::Result<()> {
    let (spec, _) = sources::named("vworld-dataset")?;
    let mut seen = Seen::nothing("vworldkr__land_forest");
    seen.note("A-1-20990101", "sha", DateTime::UNIX_EPOCH)
        .await?;
    let shelves = [
        Shelf {
            dataset: &spec.datasets["land_forest"],
            files: vec![
                listed("A-1", Some(1), 10, false),
                listed("A-2", Some(2), 10, false),
                listed("A-3", Some(3), 90, true),
                listed("A-4", None, 80, true),
            ],
            seen,
        },
        Shelf {
            dataset: &spec.datasets["land_use_plan"],
            files: vec![listed("B-1", Some(9), 10, false)],
            seen: Seen::nothing("vworldkr__land_use_plan"),
        },
    ];
    let limits = Limits {
        new_bytes_per_run: Some(15),
        agent_file_bytes: 90,
        format: None,
    };
    let plan = planned(&spec, &shelves, limits, 1)?;
    assert_eq!(plan["files"], json!(["B-1-20990109"]));
    assert_eq!(plan["task_files"], json!(["A-3-20990103"]));
    assert_eq!(
        plan["endpoints"],
        json!({"land_forest": ["A-3-20990103"], "land_use_plan": ["B-1-20990109"]})
    );
    let forest = &plan["unfetched"]["vworldkr__land_forest"];
    assert_eq!(
        (&forest["files"], &forest["bytes"], &forest["oldest_listed"]),
        (&json!(3), &json!(180), &JsonValue::Null)
    );
    assert_eq!(
        forest["lacking"][0],
        json!({"release": "A-3-20990103", "listed": "2099-01-03", "bytes": 90, "task": true})
    );
    assert_eq!(
        plan["unfetched"]["vworldkr__land_use_plan"]["oldest_listed"],
        json!("2099-01-09")
    );
    // No count is no file for the agent, and a file larger than it may be given is refused.
    assert_eq!(
        planned(&spec, &shelves, limits, 0)?["task_files"],
        json!([])
    );
    let small = Limits {
        agent_file_bytes: 89,
        ..limits
    };
    assert!(planned(&spec, &shelves, small, 1).is_err());
    Ok(())
}

#[tokio::test]
async fn a_file_only_the_agent_gives_waits_for_it_to_be_brought() -> anyhow::Result<()> {
    let (spec, _) = sources::named("vworld-dataset")?;
    let mut seen = Seen::nothing("vworldkr__land_forest");
    seen.note("A-1-20990101", "sha", DateTime::UNIX_EPOCH)
        .await?;
    let mut shelf = Shelf {
        dataset: &spec.datasets["land_forest"],
        files: vec![
            listed("A-1", Some(1), 10, true),
            listed("A-2", Some(2), 10, false),
            listed("A-3", Some(3), 10, true),
            listed("A-4", Some(4), 10, true),
        ],
        seen,
    };
    assert!(shelf.lacks_an_agents_file());
    // A-1 is in Bronze, the provider gives A-2 itself, and A-3 was brought.
    let brought = BTreeSet::from(["A-3-20990103".to_owned()]);
    assert_eq!(shelf.set_aside(Some(&brought)), ["A-4-20990104"]);
    assert_eq!(shelf.set_aside(None), ["A-3-20990103"]);
    assert!(!shelf.lacks_an_agents_file());
    assert_eq!(shelf.files.len(), 2);
    Ok(())
}
