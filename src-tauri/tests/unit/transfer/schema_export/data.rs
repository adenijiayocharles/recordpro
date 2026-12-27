use super::*;

#[test]
fn a_row_bigger_than_a_batch_is_its_own_statement() {
    let dir = tempfile::Builder::new()
        .prefix("rp-export-")
        .tempdir()
        .unwrap();
    let path = dir.path().join("out.sql");
    let mut out = Output::create(
        path.to_str().unwrap(),
        false,
        Default::default(),
        Box::new(|_| {}),
    )
    .unwrap();
    let big = format!("'{}'", "x".repeat(2 * BATCH_BYTES));
    let mut inserts = Inserts::new("INSERT INTO t (a) VALUES ".into());
    for literal in [
        "'small one'".to_string(),
        big.clone(),
        "'small two'".to_string(),
    ] {
        inserts.row(&[literal], &mut out).unwrap();
    }
    inserts.flush(&mut out).unwrap();
    inserts.flush(&mut out).unwrap();
    out.finish().unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    let statements: Vec<&str> = text.split(";\n").filter(|s| !s.is_empty()).collect();
    assert_eq!(statements.len(), 3);
    assert_eq!(statements[1], format!("INSERT INTO t (a) VALUES ({big})"));
}
