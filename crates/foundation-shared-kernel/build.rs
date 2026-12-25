//! Generates `settings::names` from the declared environment variable names (SSOT item 16).

// Build scripts must emit Cargo directives on stdout; this is not application logging.
#![allow(clippy::print_stdout, clippy::expect_used)]

use std::{env, fmt::Write as _, fs, path::Path};

const CONTRACT: &str = "../../config/environment-variable-naming.contract.json";

fn main() {
    println!("cargo:rerun-if-changed={CONTRACT}");
    let contract: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(CONTRACT).expect("the naming contract is read"))
            .expect("the naming contract is JSON");
    let declared = &contract["declared_names"];
    let out_dir = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    for (list, file) in [
        ("names", "setting_names.rs"),
        ("prefixes", "setting_prefixes.rs"),
    ] {
        let mut out = String::new();
        for name in declared[list].as_array().expect("a declared list") {
            let name = name.as_str().expect("a declared name is a string");
            assert!(
                name.bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'),
                "{name} is not an environment variable name"
            );
            let constant = name.strip_prefix("FOUNDATION_PLATFORM_").unwrap_or(name);
            writeln!(
                out,
                "/// `{name}`.\npub const {constant}: &str = \"{name}\";"
            )
            .expect("a String takes a write");
        }
        fs::write(Path::new(&out_dir).join(file), out).expect("the generated names are written");
    }
}
