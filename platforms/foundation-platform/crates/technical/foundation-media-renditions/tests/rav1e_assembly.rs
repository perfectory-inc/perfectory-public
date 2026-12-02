//! The AVIF encoder keeps rav1e's assembly where the photo ladders run (W119e, coordinator 2026-12-02).
//!
//! The AWS lanes run on ARM64 (Fargate): there rav1e resolves with `asm`, its NEON assembly built
//! by the C toolchain. The `x86_64` builds resolve without it, since rav1e's x86 assembly needs nasm,
//! which none of our `x86_64` build environments has. Without the assembly the encoder is 2-3 times
//! slower (the media renditions note of `data-go-kr-onbid.contract.json`), and the Onbid ladder was
//! the larger half of the lane's daily run. Asked of Cargo's own feature resolver (`cargo tree`,
//! resolver 2, per target; `cargo metadata` reports the union of all targets), so nothing is built.

use std::error::Error;
use std::process::Command;

/// rav1e's features as Cargo resolves this crate for `target`.
fn rav1e_features(target: &str) -> Result<Vec<String>, Box<dyn Error>> {
    // Both set by Cargo (and nextest) for the running test: no compile-time read of the crate.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")?;
    let output = Command::new(cargo)
        .current_dir(manifest_dir)
        .args([
            "tree", "--locked", "--target", target, "-e", "normal", "--prefix", "none", "--format",
            "{p}|{f}", "-i", "rav1e", "--depth", "0",
        ])
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "cargo tree for {target} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let text = String::from_utf8(output.stdout)?;
    let line = text
        .lines()
        .find(|line| line.starts_with("rav1e "))
        .ok_or_else(|| format!("rav1e is not in the {target} tree: {text}"))?;
    Ok(line
        .split_once('|')
        .map(|(_, features)| {
            features
                .split(',')
                .filter(|f| !f.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default())
}

#[test]
fn the_arm64_build_encodes_avif_with_rav1es_assembly() -> Result<(), Box<dyn Error>> {
    let features = rav1e_features("aarch64-unknown-linux-gnu")?;
    assert!(
        features.iter().any(|feature| feature == "asm"),
        "rav1e on aarch64 resolves without its assembly: {features:?}"
    );
    Ok(())
}

#[test]
fn an_x86_64_build_needs_no_nasm() -> Result<(), Box<dyn Error>> {
    for target in ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"] {
        let features = rav1e_features(target)?;
        assert!(
            !features.iter().any(|feature| feature == "asm"),
            "rav1e on {target} resolves with its assembly, which needs nasm: {features:?}"
        );
    }
    Ok(())
}
