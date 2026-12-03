//! `foundation-jobs check | generate [<platform root>]` (root ADR-0270 §1).
//!
//! `check` lists every way the committed job units and the job state `tmpfiles.d` file differ from
//! the job list and fails if any does; `generate` rewrites what differs. The platform root defaults to the current directory
//! (run it from `platforms/foundation-platform`).

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, ValueEnum};
use foundation_jobs::{
    check, check_tmpfiles, committed_dropins, render, render_tmpfiles, stale_dropins, JobList,
    TMPFILES, UNIT_DIR,
};

/// `foundation-jobs check | generate [<platform root>]`.
#[derive(Parser)]
#[command(name = "foundation-jobs")]
struct Cli {
    /// `check` lists what differs and fails if anything does; `generate` rewrites what differs.
    action: Action,
    /// The platform root.
    #[arg(default_value = ".")]
    root: PathBuf,
}

#[derive(Clone, Copy, ValueEnum)]
enum Action {
    Check,
    Generate,
}

fn main() -> ExitCode {
    let Cli { action, root } = Cli::parse();
    let mut err = std::io::stderr().lock();
    let list = match JobList::read(&root) {
        Ok(list) => list,
        Err(error) => {
            let _ = writeln!(err, "{error}");
            return ExitCode::FAILURE;
        }
    };
    let units = root.join(UNIT_DIR);
    let read =
        |file: &str| std::fs::read_to_string(units.join(file)).map_err(|error| error.to_string());
    let committed = committed_dropins(&units);
    match action {
        Action::Check => {
            let mut problems = check(&list, &read, &committed);
            problems.extend(check_tmpfiles(
                &list,
                std::fs::read_to_string(root.join(TMPFILES)).map_err(|error| error.to_string()),
            ));
            for problem in &problems {
                let _ = writeln!(err, "{problem}");
            }
            if problems.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Action::Generate => match render(&list, &read) {
            Err(problems) => {
                for problem in &problems {
                    let _ = writeln!(err, "{problem}");
                }
                ExitCode::FAILURE
            }
            Ok(rendered) => {
                for unit in rendered.iter().filter(|unit| unit.current != unit.rendered) {
                    let path = units.join(&unit.file);
                    let written = path
                        .parent()
                        .map_or(Ok(()), std::fs::create_dir_all)
                        .and_then(|()| std::fs::write(&path, &unit.rendered));
                    if let Err(error) = written {
                        let _ = writeln!(err, "{}: {error}", unit.file);
                        return ExitCode::FAILURE;
                    }
                    let _ = writeln!(err, "rendered {}", unit.file);
                }
                for file in stale_dropins(&rendered, &committed) {
                    let path = units.join(&file);
                    if let Err(error) = std::fs::remove_file(&path) {
                        let _ = writeln!(err, "{file}: {error}");
                        return ExitCode::FAILURE;
                    }
                    // The directory goes with its last drop-in.
                    if let Some(directory) = path.parent() {
                        let _ = std::fs::remove_dir(directory);
                    }
                    let _ = writeln!(err, "removed {file}");
                }
                match render_tmpfiles(&list) {
                    Ok(rendered) => {
                        if let Err(error) = std::fs::write(root.join(TMPFILES), rendered) {
                            let _ = writeln!(err, "{TMPFILES}: {error}");
                            return ExitCode::FAILURE;
                        }
                        ExitCode::SUCCESS
                    }
                    Err(problems) => {
                        for problem in &problems {
                            let _ = writeln!(err, "{problem}");
                        }
                        ExitCode::FAILURE
                    }
                }
            }
        },
    }
}
