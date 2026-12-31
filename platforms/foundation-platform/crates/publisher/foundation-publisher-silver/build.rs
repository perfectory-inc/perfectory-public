//! Lists the dataset folders the publisher is built with: each folder of `datasets/` that holds a `dataset.yaml`, its
//! SQL, and the function and contract files its `dataset.yaml` names by their path under the platform. A folder that is a
//! section of a document has its own test, `holds` of its cases.

// Build scripts must emit Cargo directives on stdout; this is not application logging.
#![allow(clippy::print_stdout, clippy::expect_used)]

use std::{
    env,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

/// The platform's folder, from this crate's.
const PLATFORM: &str = "../../..";
const WRITES: &str = "a String takes a write";

fn main() {
    println!("cargo:rerun-if-changed={PLATFORM}/datasets");
    let folders: Vec<_> = held(&Path::new(PLATFORM).join("datasets"))
        .iter()
        .filter(|group| group.is_dir())
        .flat_map(|group| held(group))
        .filter(|folder| folder.join("dataset.yaml").is_file())
        .collect();
    let mut list = format!("static FOLDERS: [Folder; {}] = [\n", folders.len());
    let mut tests = String::new();
    for folder in &folders {
        let path = under_platform(folder);
        let definition = format!("{path}/dataset.yaml");
        let name = path.trim_start_matches("datasets/");
        writeln!(list, "Folder::new({name:?}, {}, &[", text_of(&definition)).expect(WRITES);
        for file in held(folder).iter().filter(|file| is_a(file, &["sql"])) {
            let file = under_platform(file);
            let name = file.trim_start_matches(&path).trim_start_matches('/');
            writeln!(list, "({name:?}, {}),", text_of(&file)).expect(WRITES);
        }
        let definition =
            fs::read_to_string(folder.join("dataset.yaml")).expect("a dataset.yaml in UTF-8");
        if definition.lines().any(|line| line.starts_with("value:")) {
            let test = name.replace(['/', '-'], "_");
            writeln!(
                tests,
                "#[test]\nfn {test}() -> anyhow::Result<()> {{\nholds({name:?})\n}}"
            )
            .expect(WRITES);
        }
        let words = definition
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .filter_map(|line| line.split_whitespace().last());
        for file in words.filter(|word| word.contains('/')) {
            if is_a(Path::new(file), &["sql", "json"]) {
                writeln!(list, "({file:?}, {}),", text_of(file)).expect(WRITES);
            }
        }
        list.push_str("]),\n");
    }
    list.push_str("];\n");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("cargo sets OUT_DIR"));
    fs::write(out_dir.join("dataset_folders.rs"), list).expect("the list is written");
    fs::write(out_dir.join("section_tests.rs"), tests).expect("the tests are written");
}

/// What `directory` holds, by name: the same order on every disk.
fn held(directory: &Path) -> Vec<PathBuf> {
    let mut held: Vec<_> = fs::read_dir(directory)
        .expect("a folder of datasets/")
        .map(|entry| entry.expect("an entry of the folder").path())
        .collect();
    held.sort();
    held
}

fn is_a(file: &Path, kinds: &[&str]) -> bool {
    file.extension()
        .is_some_and(|kind| kinds.iter().any(|wanted| kind == *wanted))
}

/// `path` as the folders write it: under the platform, with `/`.
fn under_platform(path: &Path) -> String {
    path.strip_prefix(PLATFORM)
        .expect("a path under the platform")
        .iter()
        .map(|part| part.to_str().expect("a name in UTF-8"))
        .collect::<Vec<_>>()
        .join("/")
}

/// The expression that is the text of `file` in the built program.
fn text_of(file: &str) -> String {
    format!("include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/{PLATFORM}/{file}\"))")
}
