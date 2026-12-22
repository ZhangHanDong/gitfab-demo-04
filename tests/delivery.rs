use sha2::{Digest, Sha256};
use std::process::{Command, Output};
fn notes(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_relnotes"))
        .env_clear()
        .args(["--version", "v1.0.0", "--date", "2026-11-12"])
        .args(args)
        .output()
        .unwrap()
}

// @spec: delivery/bytes
#[test]
fn immutable_output() {
    let src = "tests/data/input.json";
    let body = notes(&[src]);
    assert!(body.status.success());
    assert_eq!(body.stdout, include_bytes!("data/expected.md"));
    assert_eq!(body.stdout, notes(&[src]).stdout);
    let hash = notes(&["--digest", src]);
    assert!(hash.status.success());
    assert_eq!(hash.stdout, include_bytes!("data/expected.digest"));
    assert_eq!(
        hash.stdout,
        format!("sha256:{}\n", hex::encode(Sha256::digest(&body.stdout))).as_bytes()
    );
}

// @spec: delivery/invalid
#[test]
fn points_to_record() {
    let rejected = notes(&["tests/data/invalid.json"]);
    assert_eq!(rejected.status.code(), Some(2));
    assert!(rejected.stdout.is_empty());
    assert!(
        String::from_utf8(rejected.stderr)
            .unwrap()
            .contains("record 2")
    );
}
