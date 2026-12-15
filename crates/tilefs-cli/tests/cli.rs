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
