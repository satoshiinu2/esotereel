use super::*;

fn kind(name: &str) -> NamespacedID {
    NamespacedID::new("test", name).unwrap()
}

#[test]
fn rejected_tail_leaves_both_indexes_unchanged() {
    let a = kind("a");
    let b = kind("b");
    let mut table = KindTable::from_order(vec![a.clone()]);

    for duplicate in [&a, &b] {
        assert!(!table.append_entries(1, &[b.clone(), duplicate.clone()]));
        assert_eq!(table.entries(), std::slice::from_ref(&a));
        assert_eq!(table.lookup(&a), Some(0));
        assert_eq!(table.lookup(&b), None);
    }
    assert!(table.append_entries(1, std::slice::from_ref(&b)));
    assert_eq!(table.lookup(&b), Some(1));
}

#[test]
fn accepts_matching_replays_and_extends_only_the_new_suffix() {
    let entries = [kind("a"), kind("b"), kind("c")];
    let mut table = KindTable::default();
    assert!(table.append_entries(0, &entries[..2]));
    assert!(table.append_entries(1, &entries[1..]));
    assert!(table.append_entries(0, &entries[..2]));
    assert!(table.append_entries(3, &[]));
    assert_eq!(table.entries(), entries);
    assert_eq!(table.lookup(&entries[2]), Some(2));
}

#[test]
fn rejects_conflicts_gaps_and_overflow() {
    let a = kind("a");
    let mut table = KindTable::from_order(vec![a.clone()]);
    let entries = [kind("b"), kind("c")];
    for start in [0, 2, KindId::MAX] {
        assert!(!table.append_entries(start, &entries));
        assert_eq!(table.entries(), std::slice::from_ref(&a));
    }
}
