use super::*;

fn config(production: bool) -> ConnectionConfig {
    let mut c = ConnectionConfig::sqlite("i".into(), "n".into(), "f".into());
    c.advanced.production = production;
    c
}

#[test]
fn production_asks_for_changes_and_not_for_reads() {
    let prod = config(true);
    assert!(production_reason(&prod, "INSERT INTO t VALUES (1)").is_some());
    assert!(production_reason(&prod, "CREATE TABLE t (x int)").is_some());
    assert!(production_reason(&prod, "UPDATE t SET x = 1 WHERE id = 2").is_some());
    assert!(production_reason(&prod, "SELECT * FROM t").is_none());
    assert!(production_reason(&prod, "EXPLAIN SELECT 1").is_none());
    // Off, nothing extra is asked.
    assert!(production_reason(&config(false), "INSERT INTO t VALUES (1)").is_none());
}
