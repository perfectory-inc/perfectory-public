use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};

use super::*;
use crate::sources;

/// A provider whose page lists this many files, none of which we receive.
struct Closed(usize);

#[async_trait]
impl Catalogue for Closed {
    async fn list(&self, _: &Dataset) -> anyhow::Result<(usize, Vec<Listed>)> {
        Ok((self.0, Vec::new()))
    }

    async fn open(&self, _: &Listed) -> anyhow::Result<Body> {
        anyhow::bail!("nothing is opened")
    }
}

/// A page keeps what it listed, so an empty one is the provider not answering us, and no "nothing new"; one that lists only
/// what we do not receive is.
#[tokio::test]
async fn a_page_that_lists_nothing_fails_the_run() -> anyhow::Result<()> {
    for source in ["vworld-dataset", "building-hub"] {
        let (spec, _) = sources::named(source)?;
        let dataset = spec.datasets.values().next().context("a dataset")?;
        assert!(super::listed(&Closed(2), dataset).await?.is_empty());
        let nothing = super::listed(&Closed(0), dataset).await.err();
        let error = nothing.context("it is refused")?;
        assert!(is_stop(&error) && !is_blocked(&error), "{error:#}");
    }
    Ok(())
}

fn listed(id: &str, day: Option<u32>, bytes: u64) -> Listed {
    Listed {
        id: id.to_owned(),
        name: format!("{id}.zip"),
        uploaded: day.and_then(|day| NaiveDate::from_ymd_opt(2099, 1, day)),
        edition: "2099-01".to_owned(),
        bytes,
        by_agent: false,
        once: false,
    }
}

#[test]
fn a_run_takes_the_newest_files_up_to_its_cap_and_always_one() {
    let mut files = vec![
        listed("A-1", Some(3), 40),
        listed("A-2", None, 1),
        listed("A-3", Some(9), 70),
        listed("A-4", Some(3), 40),
    ];
    newest_first(&mut files, |file| file);
    let ids = |files: &[Listed]| files.iter().map(|file| file.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&files), ["A-3", "A-1", "A-4", "A-2"]);
    // A smaller file behind the first that does not fit waits with it.
    assert_eq!(ids(within(&files, 110, |file| file)), ["A-3", "A-1"]);
    assert_eq!(ids(within(&files, 10, |file| file)), ["A-3"]);
    assert_eq!(within(&files[..0], 10, |file| file).len(), 0);
}

#[tokio::test]
async fn a_number_used_again_is_a_new_release() -> anyhow::Result<()> {
    let mut seen = Seen::nothing("source");
    let at = chrono::DateTime::UNIX_EPOCH;
    seen.note("A-1-20990103", "sha-3", at).await?;
    seen.note("A-11-20990105", "sha-5", at).await?;
    assert_eq!(listed("A-1", Some(3), 1).held(&seen), Some("sha-3"));
    assert_eq!(listed("A-1", Some(4), 1).held(&seen), None);
    // An undated file is known by its number alone.
    assert_eq!(listed("A-1", None, 1).held(&seen), Some("sha-3"));
    assert_eq!(listed("A-2", None, 1).held(&seen), None);
    assert_eq!(listed("A-1", None, 1).release(), "A-1-undated");
    let once = Listed {
        once: true,
        ..listed("A-1", None, 1)
    };
    assert_eq!((once.release(), once.item()), ("A-1".into(), "A-1".into()));
    let twice = [listed("A-1", Some(3), 1), listed("A-1", Some(3), 2)];
    assert!(distinct(&twice).is_err());
    assert!(distinct(&twice[..1]).is_ok());
    Ok(())
}
