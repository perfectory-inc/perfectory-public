use foundation_publisher_core::provider_outcome::{is_blocked, is_stop};
use wiremock::{matchers::any, Mock, MockServer, ResponseTemplate};

use super::*;
use crate::sources;

#[tokio::test]
async fn a_provider_that_refused_once_is_asked_nothing_more_in_the_run() -> anyhow::Result<()> {
    for status in [401_u16, 403, 407] {
        let site = MockServer::start().await;
        Mock::given(any())
            .respond_with(ResponseTemplate::new(status))
            .expect(1)
            .mount(&site)
            .await;
        let http = Http::new(&sources::named("code-go-kr")?.0, &site.uri())?;
        for what in ["one dataset", "the next"] {
            let error = http.text(what, http.get("/")).await.err();
            let error = error.context("the provider refused")?;
            assert!(is_stop(&error), "{error:#}");
        }
    }
    Ok(())
}

/// A login page in the place of a list or a file is the provider refusing the collector, whatever its status says; a page
/// that was asked for, or any other one, is not.
#[tokio::test]
async fn a_page_that_asks_to_sign_in_ends_what_the_run_asks() -> anyhow::Result<()> {
    let login = "<html><input type=\"password\"></html>";
    for (page, is_attached, refuses) in [
        (login, false, true),
        (login, true, false),
        ("<html>점검 중입니다</html>", false, false),
    ] {
        let site = MockServer::start().await;
        let mut answer = ResponseTemplate::new(200).set_body_string(page);
        if is_attached {
            answer = answer.insert_header("content-disposition", "attachment; filename=\"a.xls\"");
        }
        let mount = Mock::given(any()).respond_with(answer);
        mount.mount(&site).await;
        let mut spec = sources::named("kicox")?.0;
        "127.0.0.1".clone_into(&mut spec.media.as_mut().context("media")?.host);
        let site = || Http::new(&spec, &site.uri());

        let http = site()?;
        let file = http.file(&http.url("/file")).await;
        assert_eq!(file.is_err_and(|error| is_blocked(&error)), refuses);
        let next = http.text("the next", http.get("/")).await;
        assert_eq!(next.is_err_and(|error| is_blocked(&error)), refuses);

        if is_attached {
            continue;
        }
        let http = site()?;
        assert_eq!(http.read_of("a list", page, Ok(1))?, 1);
        let read = http.read_of("a list", page, Err::<(), _>(anyhow!("it is no list")));
        let error = read.err().context("it does not read")?;
        assert_eq!(is_blocked(&error), refuses, "{error:#}");
        let next = http.text("the next", http.get("/")).await;
        assert_eq!(next.is_err(), refuses);
    }
    Ok(())
}

/// The way out was narrow and six files came at once: a file is given up when nothing of it comes, not when it is long.
#[tokio::test]
async fn a_file_is_waited_for_while_its_bytes_keep_coming() -> anyhow::Result<()> {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let site = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let at = site.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = site.accept().await {
            tokio::spawn(async move {
                let mut asked = [0; 1024];
                let read = socket.read(&mut asked).await.unwrap_or_default();
                let stalls = String::from_utf8_lossy(&asked[..read]).starts_with("GET /stalls");
                let head = b"HTTP/1.1 200 OK\r\ncontent-length: 4\r\n\r\n";
                let mut sent = socket.write_all(head).await;
                for _ in 0..4 {
                    let wait = if stalls { 5_000 } else { 400 };
                    tokio::time::sleep(Duration::from_millis(wait)).await;
                    sent = sent.and(socket.write_all(b"x").await);
                }
                sent
            });
        }
    });
    let mut rules = sources::named("data-go-kr-onbid")?
        .0
        .media
        .context("media")?;
    rules.timeout_seconds = 1;
    let client = files_client("test", &rules)?;
    let file = async |name: &str| -> anyhow::Result<usize> {
        let answer = client.get(format!("http://{at}/{name}")).send().await?;
        Ok(answer.bytes().await?.len())
    };
    assert_eq!(file("comes").await?, 4);
    assert!(file("stalls").await.is_err());
    Ok(())
}
