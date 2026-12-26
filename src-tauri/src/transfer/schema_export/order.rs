//! Ordering objects so each is created after everything it uses.

/// The indexes of `nodes` with every node after those it needs; an edge is
/// `(needs, needed)`. Otherwise the input order is kept, and when what is left
/// only depends on itself (a cycle), the first of it goes next.
pub fn sort(nodes: &[String], edges: &[(usize, usize)]) -> Vec<usize> {
    let mut waiting = vec![0usize; nodes.len()];
    let mut needed_by = vec![Vec::new(); nodes.len()];
    for &(needs, needed) in edges {
        if needs != needed {
            waiting[needs] += 1;
            needed_by[needed].push(needs);
        }
    }
    let mut left: std::collections::BTreeSet<usize> = (0..nodes.len()).collect();
    let mut ready: std::collections::BTreeSet<usize> =
        left.iter().copied().filter(|&i| waiting[i] == 0).collect();
    let mut done = Vec::with_capacity(nodes.len());
    while let Some(next) = ready.first().or_else(|| left.first()).copied() {
        ready.remove(&next);
        left.remove(&next);
        done.push(next);
        for &other in &needed_by[next] {
            waiting[other] = waiting[other].saturating_sub(1);
            if waiting[other] == 0 && left.contains(&other) {
                ready.insert(other);
            }
        }
    }
    done
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/order.rs"]
mod tests;
