use super::*;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rustysdr_lists_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn built_in_lists_come_first_and_load_without_a_folder() {
    let dir = temp_dir("builtin");
    let entries = list(&dir).expect("list");
    assert!(entries.iter().any(|e| e.built_in));
    assert!(entries.iter().take_while(|e| e.built_in).count() >= 1);
    for entry in entries.iter().filter(|e| e.built_in) {
        let csv = load(&dir, &entry.name).expect("built-in loads");
        assert!(csv.starts_with("Freq (Hz),Enable,Notes"), "{}", entry.name);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_saved_list_round_trips_and_is_listed_after_the_built_in_ones() {
    let dir = temp_dir("roundtrip");
    let csv = "Freq (Hz),Enable,Notes\n476425000,1,Channel 1\n";
    save(&dir, "My list", csv).expect("save");
    assert_eq!(load(&dir, "My list").expect("load"), csv);
    let entries = list(&dir).expect("list");
    let last = entries.last().expect("an entry");
    assert_eq!(last.name, "My list");
    assert!(!last.built_in);
    // Saving again replaces it.
    save(&dir, "My list", "Freq (Hz),Enable,Notes\n1000,1,\n").expect("replace");
    assert!(load(&dir, "My list").expect("load").contains("1000"));
    delete(&dir, "My list").expect("delete");
    assert!(list(&dir).expect("list").iter().all(|e| e.built_in));
    // Deleting what is not there is not an error.
    delete(&dir, "My list").expect("delete again");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_built_in_list_cannot_be_replaced_or_deleted() {
    let dir = temp_dir("protected");
    let name = BUILT_IN[0].0;
    assert!(save(&dir, name, "x").is_err());
    assert!(save(&dir, &name.to_uppercase(), "x").is_err());
    assert!(delete(&dir, name).is_err());
    assert!(!dir.join(CHANNEL_LISTS_DIR).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_name_that_leaves_the_folder_is_refused() {
    let dir = temp_dir("names");
    for name in ["../escape", "a/b", "a\\b", "", "CON", ".hidden"] {
        assert!(save(&dir, name, "x").is_err(), "{name:?}");
        assert!(load(&dir, name).is_err(), "{name:?}");
        assert!(delete(&dir, name).is_err(), "{name:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn files_that_are_not_lists_are_left_out() {
    let dir = temp_dir("stray");
    let folder = dir.join(CHANNEL_LISTS_DIR);
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("notes.txt"), "x").expect("write");
    std::fs::write(folder.join("a%b.csv"), "x").expect("write");
    // A file with a built-in list's name does not shadow it.
    std::fs::write(folder.join(format!("{}.csv", BUILT_IN[0].0)), "x").expect("write");
    std::fs::write(folder.join("Good.csv"), "x").expect("write");
    let names: Vec<String> = list(&dir)
        .expect("list")
        .into_iter()
        .filter(|e| !e.built_in)
        .map(|e| e.name)
        .collect();
    assert_eq!(names, ["Good"]);
    assert!(
        load(&dir, BUILT_IN[0].0)
            .expect("load")
            .starts_with("Freq (Hz)")
    );
    let _ = std::fs::remove_dir_all(&dir);
}
