//! `jade-docx-perf <scenario> <fixture.docx>`
//!
//! Runs one cost scenario. Meant to be run under
//! `valgrind --tool=callgrind --collect-atstart=no --toggle-collect='*perf_measured_region*'`;
//! run plainly it prints the measured region's wall time, which is only a
//! sanity check. `JADE_PERF_REPEAT=<n>` runs the scenario `n` times, so a
//! sampling profiler sees more than one pass; the last pass is the one printed.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [scenario, fixture] = args.as_slice() else {
        eprintln!(
            "usage: jade-docx-perf <scenario> <fixture.docx>\nscenarios: {}",
            jade_docx_perf::SCENARIOS.join(", ")
        );
        return ExitCode::from(2);
    };
    let mut fixture = PathBuf::from(fixture);
    if !fixture.exists() {
        fixture = jade_docx_perf::repo_root()
            .join("public/fixtures")
            .join(&fixture);
    }
    let repeats = std::env::var("JADE_PERF_REPEAT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1);
    for _ in 1..repeats {
        if let Err(err) = jade_docx_perf::run(scenario, &fixture) {
            eprintln!("{scenario} {}: {err}", fixture.display());
            return ExitCode::FAILURE;
        }
    }
    match jade_docx_perf::run(scenario, &fixture) {
        Ok(()) => {
            let measured = Duration::from_nanos(jade_docx_perf::measured_region_nanos());
            eprintln!("{scenario} {}: {measured:?}", fixture.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{scenario} {}: {err}", fixture.display());
            ExitCode::FAILURE
        }
    }
}
