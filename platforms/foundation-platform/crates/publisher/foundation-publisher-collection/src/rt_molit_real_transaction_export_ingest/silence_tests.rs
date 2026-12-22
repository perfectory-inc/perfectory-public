//! How long the export client waits: on a slow answer that keeps coming, and on a silent site.

use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::RtMolitExportClient;

/// A site that answers with six bytes, one every `pace`, or never answers when `pace` is none.
async fn site(pace: Option<Duration>) -> std::io::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request).await;
            let Some(pace) = pace else {
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            };
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 6\r\n\r\n")
                .await;
            for byte in b"a,b\n1\n" {
                tokio::time::sleep(pace).await;
                let _ = stream.write_all(&[*byte]).await;
            }
        }
    });
    Ok(format!("http://{address}"))
}

#[tokio::test]
async fn a_slow_answer_that_keeps_coming_is_whole_and_a_silent_site_is_left() -> anyhow::Result<()>
{
    let silence = Duration::from_millis(600);
    let slow = site(Some(Duration::from_millis(200))).await?;
    let client = RtMolitExportClient::silent_for(slow, "synthetic".to_owned(), silence)?;
    // 1.2 s in all, twice the silence it may keep.
    let body = client
        .client
        .get(client.landing_url())
        .send()
        .await?
        .bytes()
        .await?;
    assert_eq!(body.as_ref(), b"a,b\n1\n");
    let silent = site(None).await?;
    let client = RtMolitExportClient::silent_for(silent, "synthetic".to_owned(), silence)?;
    let left = client.client.get(client.landing_url()).send().await;
    assert!(left.is_err_and(|error| error.is_timeout()));
    Ok(())
}
