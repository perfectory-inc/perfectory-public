use collection_domain::CollectionError;
use foundation_outbox::FileObjectStorage;
use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};

use super::*;
use crate::{recording_ledger::RecordingLedger, source::Whole};

/// The lane's data version is the newest landing Bronze holds: a run that lands one file of two and then fails gives none
/// (it reports nothing), so the next one, which lands nothing, has to be the one that tells the loads.
#[tokio::test]
async fn what_a_failed_run_landed_is_reported_by_the_next_that_ends_well() -> anyhow::Result<()> {
    let spec = Spec::of(
        "provider: data.go.kr\nbase_url: https://example.invalid\nuser_agent: test\nrequest_timeout_seconds: 1\ndatasets:\n  synthetic:\n    name_ko: 합성\n    institution_ko: 합성기관\n    published: yearly\n    mode:\n      files:\n        pk: \"1\"\n        format: csv\n",
    )?;
    let root = tempfile::tempdir()?;
    let (ledger, storage) = (
        RecordingLedger::default(),
        FileObjectStorage::new(root.path())?,
    );
    let out = |seen, at: &str| -> anyhow::Result<Bronze<'_>> {
        let dataset = &spec.datasets["synthetic"];
        let at = at.parse()?;
        Ok(Bronze::new(&spec, dataset, seen, &ledger, &storage, at))
    };
    let held = |out: &Bronze<'_>| {
        let mut held = Held::default();
        held.add(out);
        (held.landed, held.summary())
    };
    let reported = |at: &str| Some(json!({"last_landed_at": at}));

    let nothing = out(Seen::nothing("datagokr__synthetic"), "2099-01-01T00:00:00Z")?;
    assert_eq!(held(&nothing), (0, None));

    let mut fails = out(nothing.seen, "2099-01-02T03:04:05.123456789Z")?;
    fails
        .file("FILE_1", b"a,b\n".to_vec(), Whole::body())
        .await?;
    let mut next = out(fails.seen, "2099-01-03T00:00:00Z")?;
    assert_eq!(held(&next), (0, reported("2099-01-02T03:04:05.123456Z")));

    next.file("FILE_2", b"c,d\n".to_vec(), Whole::body())
        .await?;
    assert_eq!(held(&next), (1, reported("2099-01-03T00:00:00.000000Z")));
    Ok(())
}

#[test]
fn a_run_whose_provider_s_day_is_spent_ends_well_and_any_other_failure_fails_it() {
    let spent = || {
        let error = anyhow::Error::new(Stopped("the day's quota is spent".to_owned()));
        ("a 209901".to_owned(), error.context("asked"))
    };
    assert!(ended(Vec::new()).is_ok_and(|left| left.is_none()));
    let left = ended(vec![spent(), spent()]).ok().flatten();
    assert!(left.is_some_and(|left| left.contains("2 did not land: a 209901")));
    let other = ("b 209901".to_owned(), anyhow::anyhow!("refused"));
    assert!(ended(vec![spent(), other]).is_err());
}

/// A provider that refuses us ends the run as a failure, beside a spent quota too, and what came before it is handed on.
#[test]
fn a_run_the_provider_refused_fails_and_says_what_bronze_holds() -> anyhow::Result<()> {
    let refused = || {
        let why = "the key is not registered".to_owned();
        let error = CollectionError::ProviderAcquisitionBlocked(why);
        ("b".to_owned(), anyhow::Error::new(error))
    };
    let spent = || {
        (
            "a".to_owned(),
            Stopped("the quota is spent".to_owned()).into(),
        )
    };
    let at = "2099-01-02T03:04:05Z".parse()?;
    let held = Held {
        landed: 1,
        last: Some(at),
    };
    let error = end(&held, vec![spent(), refused()]).err();
    let error = error.context("the provider refused")?;
    assert!(is_stop(&error) && is_blocked(&error), "{error:#}");
    let landed = error.downcast_ref::<Landed>().context("what it holds")?;
    assert_eq!(
        landed.0,
        json!({"last_landed_at": "2099-01-02T03:04:05.000000Z"})
    );
    // A failure of ours beside it is asked again, which a refusal would not be.
    let ours = ("c".to_owned(), anyhow::anyhow!("the store did not answer"));
    let error = end(&Held::default(), vec![refused(), ours]).err();
    let error = error.context("the run failed")?;
    assert!(!is_stop(&error) && !error.is::<Landed>(), "{error:#}");
    Ok(())
}

/// 도로명주소's loads refuse a whole file whose names inside are not read, and only the run that receives it reads them.
#[test]
fn a_run_measures_the_whole_files_that_are_zips() -> anyhow::Result<()> {
    let zipped = |source: &str, slug: &str| -> anyhow::Result<BTreeSet<String>> {
        let (spec, _) = sources::named(source)?;
        zipped_editions(&spec, &[&spec.datasets[slug]])
    };
    assert_eq!(
        zipped("juso-public-file", "road_address_korean_full")?,
        BTreeSet::from(["jusogokr__road_address_korean_full".to_owned()])
    );
    assert!(zipped("juso-electronic-map-bulk", "road_address_korean")?.is_empty());
    Ok(())
}
