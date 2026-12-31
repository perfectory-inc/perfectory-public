//! What reading a block straight from the store costs the asker, by the client the services have: one ranged GET over TLS at a
//! time, on a connection that is open. usage: remote <bucket> <key> <bytes of the object> <times>
use std::time::Instant;

use aws_sdk_s3::{
    config::{BehaviorVersion, Credentials, Region},
    Client,
};

fn cpu() -> f64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the one out pointer is a live timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut time) };
    time.tv_sec as f64 * 1e3 + time.tv_nsec as f64 / 1e6
}

async fn read(
    client: &Client,
    bucket: &str,
    key: &str,
    start: u64,
    length: u64,
) -> Result<usize, Box<dyn std::error::Error>> {
    let answer = client
        .get_object()
        .bucket(bucket)
        .key(key)
        .range(format!("bytes={start}-{}", start + length - 1))
        .send()
        .await?;
    Ok(answer.body.collect().await?.into_bytes().len())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let (bucket, key) = (args[1].as_str(), args[2].as_str());
    let (size, times) = (args[3].parse::<u64>()?, args[4].parse::<u64>()?);
    let client = Client::from_conf(
        aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new("ap-northeast-2"))
            .credentials_provider(Credentials::new(
                "synthetic",
                "synthetic",
                None,
                None,
                "synthetic",
            ))
            .build(),
    );
    println!("| bytes a read | CPU ms | wait ms |\n|---|---|---|");
    for length in [4_096_u64, 32_768, 262_144, 1_048_576] {
        // The connection is open before the first that counts.
        read(&client, bucket, key, 0, length).await?;
        let (before, at) = (cpu(), Instant::now());
        for nth in 0..times {
            let start = nth * 7_919_993 % (size - length);
            let held = read(&client, bucket, key, start, length).await?;
            assert_eq!(held as u64, length);
        }
        println!(
            "| {length} | {:.3} | {:.3} |",
            (cpu() - before) / times as f64,
            at.elapsed().as_secs_f64() * 1e3 / times as f64
        );
    }
    Ok(())
}
