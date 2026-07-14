//! Runs the vendored pv shell test scripts (`tests/shell/cases/`) against the
//! built `rpv` binary, as part of `cargo test`. This keeps the whole suite —
//! including pv's own original test scripts — self-contained within the repo.

use std::path::Path;
use std::process::Command;

#[test]
fn vendored_pv_shell_tests() {
    // Locate the runner and the binary cargo built for us.
    let manifest = env!("CARGO_MANIFEST_DIR");
    let runner = Path::new(manifest).join("tests/shell/run.sh");
    assert!(runner.exists(), "shell runner missing: {}", runner.display());

    let bin = env!("CARGO_BIN_EXE_rpv");

    let output = Command::new("sh")
        .arg(&runner)
        .arg(bin)
        .output()
        .expect("failed to run tests/shell/run.sh");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // Surface the per-case results for visibility on failure.
    if !output.status.success() {
        panic!(
            "vendored shell tests failed (status {:?})\n--- stdout ---\n{}\n--- stderr ---\n{}",
            output.status.code(),
            stdout,
            stderr
        );
    }

    // Sanity: make sure the runner actually executed the cases.
    assert!(
        stdout.contains("000-cat:") && stdout.contains("020-stop-at-size:"),
        "runner did not execute the expected cases:\n{}",
        stdout
    );
    // No case should report FAILED.
    assert!(
        !stdout.contains("FAILED"),
        "a vendored shell case failed:\n{}",
        stdout
    );
}
