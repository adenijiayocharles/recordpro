use super::*;

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| i.to_string()).collect()
}

#[test]
fn everything_comes_after_what_it_needs() {
    // A chain, listed backwards. An edge is (needs, needed).
    assert_eq!(sort(&names(3), &[(0, 1), (1, 2)]), [2, 1, 0]);
    // A diamond: 0 needs 1 and 2, which both need 3.
    assert_eq!(
        sort(&names(4), &[(0, 1), (0, 2), (1, 3), (2, 3)]),
        [3, 1, 2, 0]
    );
}

#[test]
fn unrelated_nodes_and_cycles_keep_input_order() {
    assert_eq!(sort(&names(3), &[]), [0, 1, 2]);
    assert_eq!(sort(&names(3), &[(0, 1), (1, 0)]), [2, 0, 1]);
    assert_eq!(sort(&names(2), &[(0, 0)]), [0, 1]);
}
