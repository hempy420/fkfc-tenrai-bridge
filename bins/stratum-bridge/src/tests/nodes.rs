use super::*;

fn nodes(count: usize) -> Arc<Nodes> {
    Nodes::new(
        (0..count)
            .map(|index| NodeClient::new(&format!("http://127.0.0.1:{}", 28_800 + index)).unwrap())
            .collect(),
    )
}

#[test]
fn a_node_is_left_after_three_failed_checks_in_a_row_and_not_before() {
    let mut failover = Failover::default();
    assert_eq!(failover.decide(0, &[false, true]), Move::Stay);
    assert_eq!(failover.decide(0, &[false, true]), Move::Stay);
    // One good check starts the count again.
    assert_eq!(failover.decide(0, &[true, true]), Move::Stay);
    assert_eq!(failover.decide(0, &[false, true]), Move::Stay);
    assert_eq!(failover.decide(0, &[false, true]), Move::Stay);
    assert_eq!(failover.decide(0, &[false, true]), Move::Leave(1));
}

#[test]
fn the_first_healthy_backup_is_taken_and_none_means_staying() {
    let mut failover = Failover::default();
    for _ in 0..10 {
        assert_eq!(failover.decide(0, &[false, false, false]), Move::Stay);
    }
    assert_eq!(failover.decide(0, &[false, false, true]), Move::Leave(2));
    let mut failover = Failover::default();
    failover.decide(0, &[false, true, true]);
    failover.decide(0, &[false, true, true]);
    assert_eq!(failover.decide(0, &[false, true, true]), Move::Leave(1));
}

#[test]
fn the_main_node_is_used_again_after_three_good_checks_in_a_row() {
    let mut failover = Failover::default();
    assert_eq!(failover.decide(1, &[true, true]), Move::Stay);
    assert_eq!(failover.decide(1, &[true, true]), Move::Stay);
    assert_eq!(failover.decide(1, &[false, true]), Move::Stay);
    assert_eq!(failover.decide(1, &[true, true]), Move::Stay);
    assert_eq!(failover.decide(1, &[true, true]), Move::Stay);
    assert_eq!(failover.decide(1, &[true, true]), Move::Return);
}

#[test]
fn a_failing_backup_is_left_for_another_backup_or_the_main_node() {
    let mut failover = Failover::default();
    failover.decide(1, &[false, false, true]);
    failover.decide(1, &[false, false, true]);
    assert_eq!(failover.decide(1, &[false, false, true]), Move::Leave(2));
    let mut failover = Failover::default();
    failover.decide(2, &[true, false, false]);
    failover.decide(2, &[true, false, false]);
    // Three good checks of the main node and three failed ones of the backup: back to the main one.
    assert_eq!(failover.decide(2, &[true, false, false]), Move::Return);
}

#[test]
fn the_node_in_use_and_the_others() {
    let nodes = nodes(3);
    assert!(nodes.has_backups());
    assert_eq!(name(nodes.current()), "http://127.0.0.1:28800");
    let others: Vec<_> = nodes.others().map(name).collect();
    assert_eq!(others, ["http://127.0.0.1:28801", "http://127.0.0.1:28802"]);
    nodes.active.store(2, Ordering::Release);
    assert_eq!(name(nodes.current()), "http://127.0.0.1:28802");
    let others: Vec<_> = nodes.others().map(name).collect();
    assert_eq!(others, ["http://127.0.0.1:28800", "http://127.0.0.1:28801"]);
    assert_eq!(name(nodes.main()), "http://127.0.0.1:28800");
    assert!(!super::Nodes::new(vec![nodes.main().clone()]).has_backups());
}
