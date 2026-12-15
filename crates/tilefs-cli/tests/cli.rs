use std::process::Command;
use tilefs_fixtures::{Params, generate};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tilefs"))
}

#[test]
fn report_has_reconciliation() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("t");
    generate(&root, &Params::default()).unwrap();
    let out = bin()
        .args(["report", "--json"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["schema_version"], 1);
    #[cfg(unix)]
    assert!(v["reconciliation"]["volume_used"].as_u64().unwrap() > 0);
}

#[cfg(unix)]
#[test]
fn exit_code_3_when_unreadable() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("t");
    generate(&root, &Params::default()).unwrap();
    let locked = tilefs_fixtures::lock_directory(&root).unwrap();
    let out = bin().arg("scan").arg(&root).output().unwrap();
    tilefs_fixtures::unlock(&locked).unwrap();
    assert_eq!(out.status.code(), Some(3));
}

#[test]
fn rescan_reports_reuse_and_diff_lists_changes() {
    let t = tempfile::tempdir().unwrap();
    let root = t.path().join("t");
    let dirs = generate(
        &root,
        &Params {
            files: 120,
            files_per_dir: 8,
            ..Params::default()
        },
    )
    .unwrap();
    tilefs_fixtures::age_tree(&root, 3600).unwrap();
    let (s1, s2) = (t.path().join("s1"), t.path().join("s2"));
    let json = |store: &std::path::Path| -> serde_json::Value {
        let out = bin()
            .args(["rescan", "--json", "--store"])
            .arg(store)
            .arg(&root)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let first = json(&s1);
    let dirs_total = first["stats"]["directories_read"].as_u64().unwrap();
    let again = json(&s1);
    assert_eq!(again["stats"]["directories_read"], 0);
    assert_eq!(
        again["stats"]["directories_reused"].as_u64().unwrap(),
        dirs_total
    );
    std::fs::write(dirs[2].join("added"), vec![1u8; 5000]).unwrap();
    tilefs_fixtures::set_dir_mtime(
        &dirs[2],
        std::time::SystemTime::now() - std::time::Duration::from_secs(1800),
    )
    .unwrap();
    json(&s2);
    let out = bin()
        .args(["diff", "--json"])
        .arg(&s1)
        .arg(&s2)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let changes: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        changes
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["path"].as_str().unwrap().ends_with("added") && c["kind"] == "Added")
    );
}
