//! The perf workflow only reports a scenario that runs. A scenario broken by an
//! API change would otherwise surface as a missing row on the next pull
//! request instead of a failure on this one.

#[test]
fn every_scenario_runs_on_a_fixture() {
    let fixture = jade_docx_perf::repo_root().join("public/fixtures/contract.docx");
    for scenario in jade_docx_perf::SCENARIOS {
        jade_docx_perf::run(scenario, &fixture).unwrap_or_else(|err| panic!("{scenario}: {err}"));
    }
}

#[test]
fn an_unknown_scenario_is_an_error() {
    let fixture = jade_docx_perf::repo_root().join("public/fixtures/contract.docx");
    assert!(jade_docx_perf::run("nope", &fixture).is_err());
}

#[test]
fn formatting_mark_keystrokes_are_measured() {
    let fixture = jade_docx_perf::repo_root().join("public/fixtures/contract.docx");
    jade_docx_perf::run("keystroke-marks", &fixture)
        .expect("typing with visible formatting marks must be a measured scenario");
}

#[test]
fn diagnostic_scenarios_run_on_every_ci_fixture() {
    // The workflow's diagnostic step edits each of these; see
    // `.github/workflows/perf.yml`.
    for name in ["contract.docx", "nda.docx", "yokohama.docx"] {
        let fixture = jade_docx_perf::repo_root()
            .join("public/fixtures")
            .join(name);
        for scenario in ["keystroke-band", "enter", "enter-undo"] {
            jade_docx_perf::run(scenario, &fixture)
                .unwrap_or_else(|err| panic!("{scenario}@{name}: {err}"));
        }
    }
}
