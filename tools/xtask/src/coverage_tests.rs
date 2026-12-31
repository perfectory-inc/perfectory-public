use std::path::{Path, PathBuf};

use super::{check, discover, scripts_of, LaneTarget};
use crate::{repo_root, Area, LiveLane, NodeTests, PythonTests, AREAS};

const LANES: &[LiveLane] = &[
    LiveLane {
        name: "postgres",
        required_env: &["DATABASE_URL"],
    },
    LiveLane {
        name: "r2",
        required_env: &["R2"],
    },
];
const IGNORED: Area = Area {
    slug: "fixture",
    dir: "platforms/area",
    python_tests: &[PythonTests {
        dir: ".",
        python_path: None,
        args: &[],
        covers: &["jobs/tests"],
    }],
    node_tests: &[NodeTests {
        dir: "web",
        scripts: &["test"],
        test_script: "test",
    }],
    live_lanes: LANES,
};
/// A fresh tree under the temp dir holding `files` (path, text).
fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("xtask-coverage-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
    root
}

const MANIFEST: (&str, &str) = (
    "platforms/area/crate/Cargo.toml",
    "[package]\nname = \"fixture-crate\"\n",
);

fn target(test: &str) -> LaneTarget {
    LaneTarget {
        package: "fixture-crate".to_owned(),
        select: vec!["--test".to_owned(), test.to_owned()],
    }
}

fn problems(root: &Path, area: &Area) -> Vec<String> {
    discover(root, area).1
}

#[test]
fn a_test_that_names_its_lane_is_that_lanes_target_and_a_backend_free_one_is_none() {
    let root = tree(
        "named",
        &[
            MANIFEST,
            (
                "platforms/area/crate/tests/store.rs",
                "#[test]\n#[ignore = \"live:postgres: needs a database\"]\nfn a() {}\n",
            ),
            (
                "platforms/area/crate/tests/smoke.rs",
                "#[ignore = \"live:r2\"]\nfn b() {}\n",
            ),
            ("platforms/area/crate/tests/service/main.rs", "mod lists;\n"),
            (
                "platforms/area/crate/tests/service/lists.rs",
                "#[ignore = \"live:postgres: needs a database\"]\nfn d() {}\n",
            ),
            (
                "platforms/area/crate/tests/pure.rs",
                "/// not a gate: `#[ignore]`\n#[test]\nfn c() {}\n",
            ),
            (
                "platforms/area/crate/tests/common.rs",
                "#[ignore = \"helper\"]\n",
            ),
        ],
    );
    assert_eq!(
        discover(&root, &IGNORED),
        (
            vec![
                ("postgres", target("service")),
                ("postgres", target("store")),
                ("r2", target("smoke"))
            ],
            vec![]
        )
    );
}

#[test]
fn a_live_test_kept_under_src_runs_in_its_lane_too() {
    let live =
        "#[cfg(test)]\nmod tests {\n    #[ignore = \"live:postgres: why\"]\n    fn a() {}\n}\n";
    let target = |select: &[&str]| LaneTarget {
        package: "fixture-crate".to_owned(),
        select: select.iter().map(|arg| (*arg).to_owned()).collect(),
    };
    let library = ("platforms/area/crate/src/lib.rs", "mod part;\n");
    let module = ("platforms/area/crate/src/part.rs", live);
    assert_eq!(
        discover(&tree("own", &[MANIFEST, library, module]), &IGNORED),
        (vec![("postgres", target(&["--lib", "--bins"]))], vec![])
    );
    let binary = ("platforms/area/crate/src/main.rs", live);
    assert_eq!(
        discover(&tree("own-binary", &[MANIFEST, binary]), &IGNORED),
        (vec![("postgres", target(&["--bins"]))], vec![])
    );
    let unnamed = (
        "platforms/area/crate/src/lib.rs",
        "#[ignore = \"needs a database\"]\nfn a() {}\n",
    );
    let found = problems(&tree("own-unnamed", &[MANIFEST, unnamed]), &IGNORED);
    assert!(
        found.len() == 1 && found[0].contains("names no lane"),
        "{found:#?}"
    );
}

#[test]
fn an_ignore_that_names_no_lane_or_an_undeclared_one_is_refused() {
    let root = tree(
        "unnamed",
        &[
            MANIFEST,
            (
                "platforms/area/crate/tests/bare.rs",
                "#[ignore]\nfn a() {}\n",
            ),
            (
                "platforms/area/crate/tests/prose.rs",
                "#[ignore = \"requires PostgreSQL\"]\nfn b() {}\n",
            ),
            (
                "platforms/area/crate/tests/redis.rs",
                "#[ignore = \"live:redis: needs redis\"]\nfn c() {}\n",
            ),
        ],
    );
    let found = problems(&root, &IGNORED);
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(
        found[0].contains("bare.rs") && found[0].contains("names no lane"),
        "{found:#?}"
    );
    assert!(
        found[1].contains("prose.rs") && found[1].contains("names no lane"),
        "{found:#?}"
    );
    assert!(
        found[2].contains("redis.rs") && found[2].contains("does not declare"),
        "{found:#?}"
    );
    assert!(discover(&root, &IGNORED).0.is_empty());
}

/// A live test found by no lane would never run and look green.
#[test]
fn a_live_test_outside_every_target_is_refused() {
    let live = "#[ignore = \"live:postgres\"]\nfn a() {}\n";
    let root = tree(
        "outside",
        &[
            MANIFEST,
            ("platforms/area/crate/tests/shared/part.rs", live),
            ("platforms/area/crate/examples/shown.rs", live),
        ],
    );
    let (targets, found) = discover(&root, &IGNORED);
    assert!(targets.is_empty());
    assert!(
        found.len() == 2 && found.iter().all(|line| line.contains("in no target")),
        "{found:#?}"
    );
}

/// `--test <target> -- --ignored` selects every ignored test of the target, its modules included,
/// so a target whose tests need two backends would run one of them against nothing.
#[test]
fn a_target_whose_tests_name_two_lanes_is_refused_modules_included() {
    let root = tree(
        "two",
        &[
            MANIFEST,
            (
                "platforms/area/crate/tests/mixed.rs",
                "mod part;\n#[ignore = \"live:postgres\"]\nfn a() {}\n",
            ),
            (
                "platforms/area/crate/tests/mixed/part.rs",
                "#[ignore = \"live:r2\"]\nfn b() {}\n",
            ),
            ("platforms/area/crate/tests/whole.rs", "mod part;\n"),
            (
                "platforms/area/crate/tests/whole/part.rs",
                "#[ignore = \"live:postgres\"]\nfn c() {}\n",
            ),
        ],
    );
    let (targets, found) = discover(&root, &IGNORED);
    assert_eq!(targets, vec![("postgres", target("whole"))]);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert!(
        found[0].contains("mixed.rs") && found[0].contains("one lane"),
        "{found:#?}"
    );
}

#[test]
fn a_crate_has_one_target_and_its_main_names_every_file() {
    let main = "platforms/area/crate/tests/service/main.rs";
    let deals = ("platforms/area/crate/tests/service/deals.rs", "");
    let helper = ("platforms/area/crate/tests/service/shared/mod.rs", "");
    let named = [MANIFEST, (main, "mod deals;\nmod shared;\n"), deals, helper];
    assert_eq!(checked("one-target", &named, ""), [""; 0]);

    let found = checked("unnamed", &[MANIFEST, (main, "mod shared;\n"), deals], "");
    assert!(
        found.len() == 1 && found[0].contains("no `mod deals;`"),
        "{found:#?}"
    );
    let second = ("platforms/area/crate/tests/other.rs", "");
    let found = checked("two-targets", &[MANIFEST, (main, ""), second], "");
    assert!(
        found.len() == 1 && found[0].contains("are one target"),
        "{found:#?}"
    );
}

fn checked(name: &str, files: &[(&str, &str)], workflow: &str) -> Vec<String> {
    let root = tree(name, files);
    std::fs::write(root.join(".github/workflows/ci.yml"), workflow).unwrap();
    check(&root, &[IGNORED], &root.join(".github/workflows"))
}

const TESTCASE: &str = "import unittest\nclass T(unittest.TestCase):\n    def test_a(self): pass\n";

#[test]
fn a_python_test_file_runs_under_exactly_one_suite_or_a_workflow() {
    let run = |file: &str, workflow: &str| {
        checked(
            "python",
            &[(&format!("platforms/{file}"), TESTCASE)],
            workflow,
        )
    };
    let root = tree(
        "python-owned",
        &[("platforms/area/jobs/tests/test_owned.py", TESTCASE)],
    );
    assert_eq!(
        check(&root, &[IGNORED], &root.join(".github/workflows")),
        Vec::<String>::new()
    );

    assert!(run("x/test_named.py", "run: python3 platforms/x/test_named.py").is_empty());
    let orphan = run("x/test_orphan.py", "");
    assert!(
        orphan.len() == 1 && orphan[0].contains("claimed by no"),
        "{orphan:#?}"
    );
    let misnamed = run("x/checks.py", "");
    assert!(
        misnamed.len() == 1 && misnamed[0].contains("named outside"),
        "{misnamed:#?}"
    );
    assert!(checked(
        "helper",
        &[("platforms/x/helper.py", "def help(): pass\n")],
        ""
    )
    .is_empty());
}

#[test]
fn a_python_file_two_suites_claim_is_refused() {
    const TWICE: Area = Area {
        python_tests: &[
            PythonTests {
                dir: ".",
                python_path: None,
                args: &[],
                covers: &["jobs"],
            },
            PythonTests {
                dir: ".",
                python_path: None,
                args: &[],
                covers: &["jobs/tests"],
            },
        ],
        dir: "platforms/area",
        ..IGNORED
    };
    let root = tree(
        "python-twice",
        &[("platforms/area/jobs/tests/test_twice.py", TESTCASE)],
    );
    let found = check(&root, &[TWICE], &root.join(".github/workflows"));
    assert!(
        found.len() == 1 && found[0].contains("claimed by 2"),
        "{found:#?}"
    );
}

#[test]
fn every_cargo_workspace_is_an_area() {
    let workspace = "[workspace]\nmembers = []\n";
    assert!(checked(
        "ws-package",
        &[("tools/lib/Cargo.toml", "[package]\nname = \"lib\"\n")],
        ""
    )
    .is_empty());
    let found = checked("ws-orphan", &[("tools/stray/Cargo.toml", workspace)], "");
    assert!(
        found.len() == 1 && found[0].starts_with("tools/stray:"),
        "{found:#?}"
    );
    let root = tree("ws-area", &[("platforms/area/Cargo.toml", workspace)]);
    assert!(check(&root, &[IGNORED], &root.join(".github/workflows")).is_empty());
}

#[test]
fn a_test_script_runs_from_a_workflow_an_area_suite_or_a_local_only_declaration() {
    let manifest = r#"{"name": "x", "scripts": {"test": "vitest", "test:e2e": "playwright", "build": "tsc"}, "pnpm": {"scripts": {"test:nested": "no"}}}"#;

    const AT_ROOT: Area = Area {
        dir: "products/app",
        ..IGNORED
    };
    let root = tree("scripts", &[("products/app/web/package.json", manifest)]);
    let file = root.join("products/app/web/package.json");
    let found: Vec<String> = scripts_of(&[&file])
        .unwrap()
        .into_iter()
        .map(|(_, script)| script)
        .collect();
    assert_eq!(
        found,
        ["test", "test:e2e", "build"],
        "top-level scripts only"
    );
    let workflows = root.join(".github/workflows");
    let found = check(&root, &[AT_ROOT], &workflows);
    assert!(
        found.len() == 1 && found[0].contains("'test:e2e'"),
        "{found:#?}"
    );
    std::fs::write(workflows.join("e2e.yml"), "run: pnpm run test:e2e\n").unwrap();
    assert!(check(&root, &[AT_ROOT], &workflows).is_empty());
    // `run test:e2e_full` names another script, not this one.
    std::fs::write(workflows.join("e2e.yml"), "run: pnpm run test:e2e_full\n").unwrap();
    assert_eq!(check(&root, &[AT_ROOT], &workflows).len(), 1);
}

/// The repository itself: every live test names a lane its area declares, and every Python test,
/// workspace and test script runs somewhere (what `repository_guard` checks on each CI run).
#[test]
fn the_repository_runs_every_test_it_holds() {
    let root = repo_root();
    assert_eq!(
        check(&root, AREAS, &root.join(".github/workflows")),
        Vec::<String>::new()
    );
    let foundation = AREAS.iter().find(|area| area.slug == "foundation").unwrap();
    let lanes: Vec<&str> = discover(&root, foundation)
        .0
        .iter()
        .map(|(lane, _)| *lane)
        .collect();
    assert!(
        lanes.contains(&"postgres"),
        "the foundation postgres lane found no target: {lanes:?}"
    );
}
