use super::*;

fn docs() -> Vec<Value> {
    vec![
        json!({
            "_id": { "$oid": "6571a3c9e1b2f4a8d9c01a21" },
            "name": "=SUM(A1)",
            "n": { "$numberLong": "9000000000" },
            "at": { "$date": { "$numberLong": "1765703564000" } },
            "tags": ["a", "b"],
        }),
        json!({ "_id": { "$oid": "6571a3d0e1b2f4a8d9c01a58" }, "extra": true, "gone": null }),
    ]
}

#[test]
fn json_keeps_extended_types_and_is_one_array() {
    let text = format_documents(&docs(), DocFormat::Json).unwrap();
    let back: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(back, Value::Array(docs()));
    assert_eq!(format_documents(&[], DocFormat::Json).unwrap(), "[]\n");
}

#[test]
fn json_lines_is_one_document_per_line() {
    let text = format_documents(&docs(), DocFormat::JsonLines).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(serde_json::from_str::<Value>(lines[1]).unwrap(), docs()[1]);
}

#[test]
fn csv_has_a_column_per_field_and_plain_text_cells() {
    let text = format_documents(&docs(), DocFormat::Csv).unwrap();
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("_id,name,n,at,tags,extra,gone"));
    // The formula in `name` is guarded, the date is ISO text, the array stays JSON.
    assert_eq!(
        lines.next(),
        Some(
            "6571a3c9e1b2f4a8d9c01a21,'=SUM(A1),9000000000,2025-12-14T09:12:44Z,\"[\"\"a\"\",\"\"b\"\"]\",,"
        )
    );
    assert_eq!(lines.next(), Some("6571a3d0e1b2f4a8d9c01a58,,,,,true,"));
}

#[test]
fn a_csv_with_too_many_columns_is_refused() {
    let wide: Value = (0..=MAX_COLUMNS)
        .map(|i| (format!("f{i}"), json!(1)))
        .collect::<serde_json::Map<_, _>>()
        .into();
    let e = format_documents(std::slice::from_ref(&wide), DocFormat::Csv)
        .unwrap_err()
        .to_string();
    assert!(e.contains("different fields"), "{e}");
    // JSON has no such limit.
    assert!(format_documents(std::slice::from_ref(&wide), DocFormat::Json).is_ok());
}

#[test]
fn many_rows_are_written_in_order_across_chunks() {
    let docs: Vec<Value> = (0..CHUNK_ROWS * 2 + 5).map(|i| json!({ "i": i })).collect();
    let text = format_documents(&docs, DocFormat::Csv).unwrap();
    assert_eq!(text.lines().count(), docs.len() + 1);
    assert_eq!(
        text.lines().last(),
        Some(format!("{}", docs.len() - 1).as_str())
    );
}

#[test]
fn tsv_uses_tabs() {
    let text = format_documents(&docs()[1..], DocFormat::Tsv).unwrap();
    assert!(text.lines().next().unwrap().contains('\t'));
}
