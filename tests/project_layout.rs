//! The repository's own convention: unit tests live in their own files, not in the code's.
//!
//! `foo.rs` ends with `#[cfg(test)] mod tests;` and the tests are in `foo/tests.rs` (beside it
//! for `mod.rs`, `lib.rs` and `main.rs`). The module is still a child, so it can test private
//! items.

use std::path::{Path, PathBuf};

const SOURCE_DIRS: [&str; 5] = [
    "src",
    "messages/src",
    "engine/src",
    "ui/src",
    "settings/src",
];

fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("source directory") {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The lines, counted from 1, where a test module is written out in place.
fn inline_test_modules(text: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut for_tests = false;
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.starts_with("#[cfg(") && line.contains("test") {
            for_tests = true;
        } else if for_tests && !line.is_empty() && !line.starts_with('#') && !line.starts_with("//")
        {
            let item = line.trim_start_matches("pub(crate) ");
            let item = item.trim_start_matches("pub ");
            if item.starts_with("mod ") && item.ends_with('{') {
                found.push(index + 1);
            }
            for_tests = false;
        }
    }
    found
}

#[test]
fn unit_tests_are_in_their_own_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in SOURCE_DIRS {
        rust_files(&root.join(dir), &mut files);
    }
    let offenders: Vec<String> = files
        .iter()
        .flat_map(|path| {
            let text = std::fs::read_to_string(path).expect("source file");
            inline_test_modules(&text)
                .into_iter()
                .map(move |line| format!("{}:{line}", path.display()))
        })
        .collect();
    assert!(
        offenders.is_empty(),
        "move these test modules into files of their own:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_check_sees_an_inline_module() {
    let inline = "fn a() {}\n#[cfg(test)]\n#[allow(unused)]\npub(crate) mod tests {\n}\n";
    assert_eq!(inline_test_modules(inline), [4]);
    let spaced = "#[cfg(test)]\n\n// Why.\nmod tests {\n}\n";
    assert_eq!(inline_test_modules(spaced), [4]);
    let apart = "#[cfg(test)]\nmod tests;\n#[cfg(test)]\nfn helper() {\n}\nmod other {\n}\n";
    assert_eq!(inline_test_modules(apart), [0_usize; 0]);
}
