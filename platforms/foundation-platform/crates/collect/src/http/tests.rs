use foundation_publisher_core::provider_outcome::is_stop;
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
