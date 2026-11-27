//! Writing a fixture leaves nothing behind. This is the only test in its binary, so no other
//! thread creates scratch files while it counts.

use thing_testkit::fixture::Fixture;

fn scratch_entries() -> Vec<String> {
    let prefix = "thing-testkit-";
    let mut names: Vec<String> = std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .filter_map(|entry| entry.unwrap().file_name().into_string().ok())
        .filter(|name| name.starts_with(prefix) && name.contains(&format!("-{}-", std::process::id())))
        .collect();
    names.sort();
    names
}

#[test]
fn writing_a_fixture_leaves_no_scratch_file_or_lock_behind() {
    let before = scratch_entries();
    let stack = std::thread::Builder::new().stack_size(16 * 1024 * 1024);
    stack
        .spawn(|| {
            for fixture in Fixture::ALL {
                fixture.write();
            }
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(scratch_entries(), before);
}
