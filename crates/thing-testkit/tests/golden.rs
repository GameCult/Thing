//! The bless door compares and never writes unless `THING_BLESS=1`. These tests assume it is
//! unset; the bless job runs only the fixtures test.

use std::panic::catch_unwind;
use std::path::PathBuf;

use thing_testkit::golden;

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("golden-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_mismatch_panics_naming_the_file_and_leaves_it_unchanged() {
    let dir = scratch("mismatch");
    std::fs::write(dir.join("a.bin"), b"committed").unwrap();

    assert_eq!(golden::check(&dir, "a.bin", b"committed"), b"committed");

    let panic = catch_unwind(|| golden::check(&dir, "a.bin", b"different")).unwrap_err();
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(message.contains("a.bin"), "the panic names the file: {message}");
    assert_eq!(std::fs::read(dir.join("a.bin")).unwrap(), b"committed");
}

#[test]
fn a_missing_file_is_a_failure_not_a_write() {
    let dir = scratch("missing");
    assert!(catch_unwind(|| golden::check(&dir, "absent.bin", b"x")).is_err());
    assert!(catch_unwind(|| golden::read(&dir, "absent.bin")).is_err());
    assert!(!dir.join("absent.bin").exists());
}

#[test]
fn the_text_beside_the_binary_is_compared_too() {
    let dir = scratch("text");
    std::fs::write(dir.join("s.bin"), b"bytes").unwrap();
    std::fs::write(dir.join("s.txt"), "text").unwrap();

    assert_eq!(golden::check_with_text(&dir, "s", b"bytes", "text"), b"bytes");

    let panic = catch_unwind(|| golden::check_with_text(&dir, "s", b"bytes", "other")).unwrap_err();
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(message.contains("s.txt"), "the panic names the text file: {message}");
    assert_eq!(std::fs::read(dir.join("s.txt")).unwrap(), b"text");

    assert!(catch_unwind(|| golden::check_with_text(&dir, "s", b"changed", "text")).is_err());
    assert_eq!(std::fs::read(dir.join("s.bin")).unwrap(), b"bytes");
}

#[test]
fn read_returns_the_committed_bytes() {
    let dir = scratch("read");
    std::fs::write(dir.join("r.bin"), b"abc").unwrap();
    assert_eq!(golden::read(&dir, "r.bin"), b"abc");
}

/// Re-runs this binary with THING_BLESS=1 so the writer is observed without touching this
/// process's environment.
#[test]
fn blessing_writes_the_file_and_the_text() {
    let dir = scratch("bless");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "bless_child", "--test-threads=1"])
        .env("THING_BLESS", "1")
        .env("THING_BLESS_CHILD_DIR", &dir)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(std::fs::read(dir.join("b.bin")).unwrap(), b"blessed");
    assert_eq!(std::fs::read(dir.join("t.bin")).unwrap(), b"tb");
    assert_eq!(std::fs::read(dir.join("t.txt")).unwrap(), b"tt");
}

/// The child half of the test above; does nothing in a normal run.
#[test]
fn bless_child() {
    if let Ok(dir) = std::env::var("THING_BLESS_CHILD_DIR") {
        let dir = PathBuf::from(dir);
        golden::check(&dir, "b.bin", b"blessed");
        golden::check_with_text(&dir, "t", b"tb", "tt");
    }
}
