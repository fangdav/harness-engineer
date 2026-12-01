//! Runs the slow-lane eval harness's own tests against the `harness` binary this build produced,
//! so the grader's first gate is the product's `check-change` and not a stale copy of it.

#[test]
fn the_slow_lane_eval_harness_passes_its_own_tests() {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../evals/slow-lane/test_run.py"
    );
    let out = std::process::Command::new("python3")
        .args(["-I", script])
        .env("HARNESS_EVAL_HARNESS", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs the eval harness, so it must be installed");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
