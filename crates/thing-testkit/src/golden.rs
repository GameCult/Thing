//! The one bless door. `THING_BLESS=1` writes; any other run compares and never writes.

use std::path::Path;

fn blessing() -> bool {
    std::env::var("THING_BLESS").as_deref() == Ok("1")
}

/// Bless the file or compare against it. Returns the committed bytes. A mismatch panics naming
/// the file and leaves it unchanged.
pub fn check(dir: &Path, file: &str, produced: &[u8]) -> Vec<u8> {
    let path = dir.join(file);
    if blessing() {
        std::fs::write(&path, produced).unwrap_or_else(|error| panic!("{file}: {error}"));
    }
    let committed = std::fs::read(&path).unwrap_or_else(|error| panic!("{file}: {error}"));
    assert_eq!(committed, produced, "{file}: the committed golden differs from what the crate writes");
    committed
}

/// Bless or compare `stem.bin` and `stem.txt` together: the binary is the oracle, the text is
/// compared too so it cannot rot. Returns the committed binary.
pub fn check_with_text(dir: &Path, stem: &str, bytes: &[u8], text: &str) -> Vec<u8> {
    let committed = check(dir, &format!("{stem}.bin"), bytes);
    check(dir, &format!("{stem}.txt"), text.as_bytes());
    committed
}

/// Read a committed file. Never writes: backends read core's goldens through this.
pub fn read(dir: &Path, file: &str) -> Vec<u8> {
    std::fs::read(dir.join(file)).unwrap_or_else(|error| panic!("{file}: {error}"))
}
