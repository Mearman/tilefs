use tilefs_core::{PortableWalker, ScanOptions, Tree, native_walker, scan};
use tilefs_fixtures::{Params, generate};

fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    generate(&t.path().join("t"), &Params::default()).unwrap();
    t
}

#[test]
fn hard_link_counted_once() {
    let t = fixture();
    let s = scan(
        &PortableWalker::default(),
        &t.path().join("t"),
        &ScanOptions::default(),
    )
    .unwrap();
    assert_eq!(s.stats.hard_link_duplicates, 1);
    let sum: u64 = (0..s.tree.nodes.len() as u32)
        .filter(|&i| s.tree.node(i).kind == tilefs_core::Kind::File)
        .map(|i| s.tree.node(i).own_physical)
        .sum();
    assert_eq!(s.tree.node(Tree::ROOT).physical, sum);
}

#[cfg(unix)]
#[test]
fn unreadable_directory_is_reported() {
    let t = fixture();
    let root = t.path().join("t");
    let locked = tilefs_fixtures::lock_directory(&root).unwrap();
    let s = scan(&PortableWalker::default(), &root, &ScanOptions::default()).unwrap();
    tilefs_fixtures::unlock(&locked).unwrap();
    assert!(
        s.unreadable.iter().any(|u| u.path.ends_with("locked")),
        "{:?}",
        s.unreadable
    );
}

#[test]
fn native_walker_agrees_with_portable_walker() {
    let t = fixture();
    let root = t.path().join("t");
    let a = scan(&PortableWalker::default(), &root, &ScanOptions::default()).unwrap();
    let b = scan(native_walker().as_ref(), &root, &ScanOptions::default()).unwrap();
    assert_eq!(
        a.tree.node(Tree::ROOT).logical,
        b.tree.node(Tree::ROOT).logical
    );
    assert_eq!(a.stats.entries, b.stats.entries);
    #[cfg(unix)]
    assert_eq!(
        a.tree.node(Tree::ROOT).physical,
        b.tree.node(Tree::ROOT).physical
    );
}

#[test]
fn scan_is_deterministic_across_thread_counts() {
    let t = fixture();
    let root = t.path().join("t");
    let one = scan(
        &PortableWalker::default(),
        &root,
        &ScanOptions {
            threads: 1,
            ..ScanOptions::default()
        },
    )
    .unwrap();
    let many = scan(
        &PortableWalker::default(),
        &root,
        &ScanOptions {
            threads: 8,
            ..ScanOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        one.tree.node(Tree::ROOT).physical,
        many.tree.node(Tree::ROOT).physical
    );
    assert_eq!(
        one.stats.hard_link_duplicates,
        many.stats.hard_link_duplicates
    );
}
