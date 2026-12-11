#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[cfg(target_os = "macos")]
use std::fs;
#[cfg(target_os = "macos")]
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

/// Runs the release check on `binary` for `target`.
fn check(binary: &str, target: &str) -> Output {
    Command::new("sh")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/macos-binary-starts.sh"))
        .arg(binary)
        .arg(target)
        .output()
        .unwrap()
}

/// A binary the check cannot read fails the release.
/// Given: a path with no file at it.
/// When: the check runs for the Intel target, the one no later step
/// starts on the release runner.
/// Then: it exits non-zero.
///
/// Why it matters: the check guards a crash that only a launch shows, and
/// a check that passes a binary it never read ships that crash.
#[test]
fn a_binary_the_check_cannot_read_fails_it() {
    // Given, when:
    let output = check("/no/such/hearth", "x86_64-apple-darwin");

    // Then:
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The binary this build made passes the check.
/// Given: the hearth binary of this build and the target of this machine.
/// When: the check runs.
/// Then: it exits zero.
///
/// Why it matters: a check that fails a sound binary blocks every release.
#[cfg(target_os = "macos")]
#[test]
fn the_built_binary_passes_the_check() {
    // Given, when:
    let target = format!("{}-apple-darwin", std::env::consts::ARCH);
    let output = check(env!("CARGO_BIN_EXE_hearth"), &target);

    // Then:
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Release validation rejects artifacts that cannot run on the named target.
/// Given: Hearth built for this machine and an Intel Mach-O object file.
/// When: the check receives a mismatched target or an object in place of a program.
/// Then: it refuses each artifact.
/// Why it matters: Intel release artifacts do not run on the ARM release runner.
#[cfg(target_os = "macos")]
#[test]
fn rejects_the_wrong_architecture_and_non_executables() {
    // Given:
    let folder = std::env::temp_dir().join(format!("hearth-release-check-{}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let object = folder.join("object.o");
    assert!(
        Command::new("cc")
            .args(["-arch", "x86_64", "-x", "c", "-c", "/dev/null", "-o"])
            .arg(&object)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(&object, fs::Permissions::from_mode(0o755)).unwrap();
    let binary = env!("CARGO_BIN_EXE_hearth");
    let other_target = if cfg!(target_arch = "aarch64") {
        "x86_64-apple-darwin"
    } else {
        "aarch64-apple-darwin"
    };

    // When:
    let wrong_architecture = check(binary, other_target);
    let wrong_type = check(object.to_str().unwrap(), "x86_64-apple-darwin");
    let unknown_target = check(binary, "unknown-target");
    fs::remove_dir_all(folder).unwrap();

    // Then:
    assert!(
        !wrong_architecture.status.success(),
        "accepted the wrong architecture"
    );
    assert!(!wrong_type.status.success(), "accepted a linkable object");
    assert!(
        !unknown_target.status.success(),
        "accepted an unknown target"
    );
}
