//! What a process holds after many questions, by how its client is made: `each` a new one a question, `read` the same and
//! the answer read to its end, `build` a new one that asks nothing, `one` a client kept.
use std::{env, time::Duration};

fn held() -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let of = |name: &str| {
        let line = status.lines().find(|line| line.starts_with(name));
        line.and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("?")
            .to_owned()
    };
    format!("anon {} kB, threads {}", of("RssAnon"), of("Threads"))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("a client")
}

#[tokio::main]
async fn main() {
    let (mode, url) = (
        env::args().nth(1).expect("a mode"),
        env::args().nth(2).expect("an address"),
    );
    let kept = client();
    for asked in 0..=1000u32 {
        if asked % 200 == 0 {
            println!("{mode} {asked}: {}", held());
        }
        match mode.as_str() {
            "build" => drop(client()),
            "one" => drop(kept.get(&url).send().await.expect("an answer")),
            "read" => drop(
                client()
                    .get(&url)
                    .send()
                    .await
                    .expect("an answer")
                    .bytes()
                    .await
                    .expect("a body"),
            ),
            _ => drop(client().get(&url).send().await.expect("an answer")),
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_secs(12)).await;
    println!("{mode} after: {}", held());
}
