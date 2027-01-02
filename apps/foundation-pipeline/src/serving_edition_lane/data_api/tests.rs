//! The data API's tasks, as servers that answer what each is told to.

use anyhow::Context as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::*;

const STATE: &str = "7-0a1b";
/// A parcel's number, by which one is asked for.
const ASKED: &str = "/v1/parcels/9999900001100010000";

fn run_at(at: String) -> anyhow::Result<DataApi> {
    Ok(DataApi {
        client: reqwest::Client::builder().timeout(ANSWER).build()?,
        at,
        header: &policy()?.next_header,
        pause: Duration::from_millis(1),
    })
}

/// A task that answers `status` to `to` when it is asked of [`STATE`], so many times.
async fn task(to: &str, status: u16, times: u64) -> MockServer {
    let server = MockServer::start().await;
    also(&server, to, status, times).await;
    server
}

/// Then it answers this.
async fn also(server: &MockServer, to: &str, status: u16, times: u64) {
    let asked = policy().unwrap().next_header.as_str();
    let answer = ResponseTemplate::new(status).set_body_string("told");
    Mock::given(method("GET"))
        .and(path(to))
        .and(header(asked, STATE))
        .respond_with(answer)
        .up_to_n_times(times)
        .mount(server)
        .await;
}

/// An address nobody listens at any more.
fn gone() -> anyhow::Result<SocketAddr> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?)
}

#[tokio::test]
async fn an_edition_is_open_when_every_task_has_it_open() -> anyhow::Result<()> {
    let (ready, closed) = (task(EDITION, 200, 9).await, task(EDITION, 503, 9).await);
    let (open, shut) = (*ready.address(), *closed.address());
    let api = run_at(open.to_string())?;
    assert!(!api.every_one_opens(&[shut, open], STATE).await);
    let asked = ready.received_requests().await.context("no record")?;
    assert_eq!(asked.len(), 1, "each opens it when it is asked");
    assert!(api.every_one_opens(&[open, open], STATE).await);
    assert!(!api.every_one_opens(&[open, gone()?], STATE).await);
    assert!(!api.every_one_opens(&[open], "7-other").await);
    assert!(
        !api.every_one_opens(&[], STATE).await,
        "no task is not every task"
    );
    Ok(())
}

#[tokio::test]
async fn a_run_waits_while_the_service_opens_an_edition() -> anyhow::Result<()> {
    let opening = task(EDITION, 503, 2).await;
    also(&opening, EDITION, 200, 1).await;
    let api = run_at(opening.address().to_string())?;
    assert!(api.opens(STATE).await?);
    assert!(
        !api.opens(STATE).await?,
        "it waits no longer than opening takes"
    );
    assert!(
        !run_at("no-such-name.invalid:1".to_owned())?
            .opens(STATE)
            .await?
    );
    Ok(())
}

#[tokio::test]
async fn what_is_not_there_is_another_answer_than_none() -> anyhow::Result<()> {
    let told = task(ASKED, 200, 1).await;
    also(&told, ASKED, 404, 1).await;
    let api = run_at(told.address().to_string())?;
    assert_eq!(api.ask(ASKED, STATE).await?, Some(Bytes::from("told")));
    assert_eq!(api.ask(ASKED, STATE).await?, None);
    Ok(())
}

/// A task that is replaced meanwhile answers nothing, and the one that comes opens the edition first.
#[tokio::test]
async fn a_question_is_asked_again_and_its_failure_names_no_parcel() -> anyhow::Result<()> {
    let busy = task(ASKED, 503, 2).await;
    also(&busy, ASKED, 200, 1).await;
    let api = run_at(busy.address().to_string())?;
    assert!(api.ask(ASKED, STATE).await?.is_some());

    let broken = task(ASKED, 500, 99).await;
    for (at, why) in [(*broken.address(), "500"), (gone()?, "request")] {
        let failed = run_at(at.to_string())?.ask(ASKED, STATE).await.err();
        let failed = format!("{:#}", failed.context("it was told something")?);
        assert!(failed.contains(why), "{failed}");
        assert!(!failed.contains("99999"), "{failed}");
    }
    let asked = broken.received_requests().await.context("no record")?;
    assert_eq!(asked.len(), ASKINGS);
    Ok(())
}
