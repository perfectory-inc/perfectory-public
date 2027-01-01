use chrono::Duration;
use foundation_disposable_database::{shared_login, TestResult};
use foundation_outbox::FileObjectStorage;
use uuid::Uuid;

use super::*;
use crate::{
    bronze::Bronze,
    content_spool::{SpoolDir, SPOOL_MIN_FREE_BYTES},
    mode::releases::{Body, Listed, Spool},
    received::Rule,
    source::Whole,
    spec::Spec,
};

/// One synthetic dataset, named so that nothing else in the database is its.
struct Rig {
    spec: Spec,
    slug: String,
    storage: FileObjectStorage,
    tables: PgPool,
    root: tempfile::TempDir,
}

impl Rig {
    async fn of(mode: &str) -> TestResult<Self> {
        let slug = format!("of_{}", Uuid::now_v7().simple());
        let root = tempfile::tempdir()?;
        Ok(Self {
            spec: Spec::of(&format!(
                "provider: data.go.kr\nbase_url: https://example.invalid\nuser_agent: test\nrequest_timeout_seconds: 1\ndatasets:\n  {slug}:\n    name_ko: 합성\n    institution_ko: 합성기관\n    published: yearly\n    mode:\n      {mode}\n"
            ))?,
            slug,
            storage: FileObjectStorage::new(root.path().join("store"))?,
            tables: shared_login("foundation_api").await?,
            root,
        })
    }

    /// The run that starts `hours` after the first.
    async fn run(&self, hours: i64, rule: Option<Rule>) -> anyhow::Result<Bronze<'_>> {
        let dataset = &self.spec.datasets[&self.slug];
        let at = at(hours)?;
        Bronze::open(&self.spec, dataset, rule, &self.storage, &self.tables, at).await
    }

    fn item(&self, id: &str) -> String {
        format!("{}-{id}", self.slug.replace('_', "-"))
    }
}

fn at(hours: i64) -> anyhow::Result<DateTime<Utc>> {
    let first: DateTime<Utc> = "2020-01-02T03:04:05Z".parse()?;
    Ok(first + Duration::hours(hours))
}

/// A file is new when it is another than the last one, whatever the provider calls it.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_run_knows_what_every_run_before_it_was_given() -> TestResult {
    let rig = Rig::of("files: {pk: \"1\", format: csv}").await?;
    let (mut known, mut landed) = (Seen::default(), Vec::new());
    for (hours, (id, bytes)) in (0..).zip([
        ("FILE_1", "a,b\n"),
        ("FILE_2", "a,b\n"),
        ("FILE_3", "c,d\n"),
        ("FILE_4", "a,b\n"),
        ("FILE_4", "a,b\n"),
    ]) {
        let mut out = rig.run(hours, None).await?;
        assert_eq!(out.seen, known, "before {id}");
        out.file(id, bytes.into(), Whole::body()).await?;
        out.note("page", id).await?;
        landed.push(out.landed());
        known = out.seen;
    }
    assert_eq!(landed, [1, 0, 1, 1, 0]);
    let mut out = rig.run(5, None).await?;
    out.pass("rows_1", &["{}".to_owned()], Whole::counted(1, 1)?)
        .await?;
    let next = rig.run(6, None).await?;
    assert_eq!(next.seen, out.seen);
    assert_eq!(next.seen.get("page"), Some("FILE_4"));
    assert_eq!(next.seen.when(&rig.item("file-4")), Some(at(3)?));
    assert_eq!(next.seen.last_landed(), Some(rig.item("rows-1").as_str()));
    assert_eq!(next.last_landed_at(), Some(at(5)?));
    Ok(())
}

/// A provider uses a number again for its next upload: each upload is known as its own.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn uploads_under_one_number_are_told_apart() -> TestResult {
    let rig = Rig::of("releases: {service: MK, pk: \"1\"}").await?;
    let spool = Spool {
        dir: SpoolDir::with_free_bytes(&rig.root.path().join("spool"), |_| {
            Ok(SPOOL_MIN_FREE_BYTES * 2)
        })?,
        storage: &rig.storage,
    };
    // The third upload is the second one's bytes again.
    let uploads: [(&str, &'static [u8]); 3] = [
        ("2020-01-10", b"PK\x03\x04first"),
        ("2020-02-01", b"PK\x03\x04second"),
        ("2020-03-01", b"PK\x03\x04second"),
    ];
    let (mut releases, mut landed) = (Vec::new(), 0);
    for (hours, (day, bytes)) in (0..).zip(uploads) {
        let mut out = rig.run(hours, None).await?;
        let length = u64::try_from(bytes.len())?;
        let file = Listed {
            id: "30001-9001".to_owned(),
            name: "SYNTHETIC_99.zip".to_owned(),
            uploaded: Some(day.parse()?),
            edition: "2020-01".to_owned(),
            bytes: length,
            by_agent: false,
            once: false,
        };
        assert!(file.held(&out.seen).is_none(), "{day}");
        let given = futures_util::stream::iter([Ok(bytes::Bytes::from_static(bytes))]);
        let body = Body {
            name: file.name.clone(),
            content_type: "application/zip".to_owned(),
            bytes: length,
            stream: Box::pin(given),
        };
        let came = out.stream(&file, body, &spool).await?;
        out.received(&file.item(), &came);
        landed += out.landed();
        assert_eq!(rig.run(hours + 1, None).await?.seen, out.seen);
        releases.push(file);
    }
    assert_eq!(landed, 2);
    let known = rig.run(3, None).await?.seen;
    assert!(releases.iter().all(|file| file.held(&known).is_some()));
    assert_eq!(known.last_landed(), Some("30001-9001-20200201"));
    let items: Vec<_> = known.items().map(|(item, ..)| item).collect();
    assert_eq!(
        items,
        [
            "30001-9001-20200110",
            "30001-9001-20200201",
            "30001-9001-20200301"
        ]
    );
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_month_read_again_is_as_of_its_last_reading() -> TestResult {
    let rig = Rig::of("months: {path: /SyntheticSvc/getSynthetic}").await?;
    for (hours, line) in (0..).zip(["{\"read\": 1}", "{\"read\": 2}"]) {
        let mut out = rig.run(hours, None).await?;
        out.month("202003", &[line.to_owned()], Whole::counted(1, 1)?)
            .await?;
        assert_eq!(out.landed(), 1);
        let next = rig.run(hours + 1, None).await?;
        assert_eq!(next.seen, out.seen);
        assert_eq!(next.received_at("202003"), Some(at(hours)?));
        assert_eq!(
            next.month_lines("202003").await?,
            Some(vec![line.to_owned()])
        );
    }
    Ok(())
}

/// What the answers of a file tell is as of the run that asked them, and no run counts them again.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn what_the_answers_tell_is_known_to_the_next_run() -> TestResult {
    let rig = Rig::of("answers: {path: /SyntheticSvc/getSynthetic, file: synthetic}").await?;
    // How many answers named each item, over the ones before.
    let told: Told = |seen, lines| {
        let mut told = BTreeMap::new();
        for line in lines {
            let item = line?["item"].as_str().context("item")?.to_owned();
            let before = told.get(&item).map(String::as_str).or(seen.get(&item));
            let before: u32 = before.map_or(Ok(0), str::parse)?;
            told.insert(item, (before + 1).to_string());
        }
        Ok(told)
    };
    let rule = Some(Rule { told, version: 1 });
    for (hours, lines) in (0..).zip([["A", "B"], ["B", "C"]]) {
        let mut out = rig.run(hours, rule).await?;
        let lines = lines.map(|item| format!("{{\"item\": \"{item}\"}}"));
        out.answers(&lines, Whole::body()).await?;
        assert_eq!(out.landed(), 1);
    }
    for _ in 0..2 {
        let known = rig.run(2, rule).await?.seen;
        let items: Vec<_> = known.items().collect();
        let (first, second) = (at(0)?, at(1)?);
        assert_eq!(
            items,
            [("A", "1", first), ("B", "2", second), ("C", "1", second)]
        );
        assert_eq!(
            (known.last_landed(), known.last_landed_at()),
            (None, Some(second))
        );
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_run_cannot_change_or_remove_what_came() -> TestResult {
    let tables = shared_login("foundation_api").await?;
    for statement in [
        "UPDATE collect.received SET now = 'x'",
        "DELETE FROM collect.received",
        "TRUNCATE collect.received",
        "UPDATE collect.zip SET outcome = 'zip'",
        "DELETE FROM collect.zip",
    ] {
        let mut table = tables.begin().await?;
        let refused = sqlx::query(statement).execute(&mut *table).await;
        assert!(refused.is_err(), "{statement}");
    }
    Ok(())
}
