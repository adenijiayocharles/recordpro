#[test]
fn reading_refuses_other_file_types_hidden_folders_and_links_to_them() {
    let dir = std::env::temp_dir().join(format!("rp-read-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join(".secret")).unwrap();
    std::fs::write(dir.join("ok.csv"), "a,b\n1,2\n").unwrap();
    std::fs::write(dir.join("key"), "PRIVATE").unwrap();
    std::fs::write(dir.join(".secret/data.csv"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("key"), dir.join("link.csv")).unwrap();
    let read = |n: &str| read_text(dir.join(n).to_str().unwrap());
    assert!(read("ok.csv").is_ok());
    assert!(read("key").is_err());
    assert!(read(".secret/data.csv").is_err());
    #[cfg(unix)]
    assert!(read("link.csv").is_err(), "a link to a key file was read");
    std::fs::remove_dir_all(&dir).unwrap();
}

use super::*;

fn map(i: usize, c: &str) -> ColumnMapping {
    ColumnMapping {
        file_index: i,
        column: Some(c.into()),
        clean_number: false,
        date_format: None,
    }
}
fn parsed(text: &str) -> Parsed {
    parse(text, None).unwrap()
}
fn opts() -> ImportOptions {
    ImportOptions {
        empty_as_null: true,
    }
}

#[test]
fn parses_quotes_blank_lines_and_ragged_rows() {
    let p = parsed("Company,Notes\n\"Halden, Co.\",\"say \"\"hi\"\"\"\n\nshort\n");
    assert_eq!(p.headers, ["Company", "Notes"]);
    assert_eq!(p.rows, [vec!["Halden, Co.", "say \"hi\""], vec!["short"]]);
    assert!(parse("", None).is_err());
}

#[test]
fn detects_the_delimiter() {
    assert_eq!(detect_delimiter("a;b;c\n1;2;3\n"), ';');
    assert_eq!(detect_delimiter("a\tb\n1\t2\n"), '\t');
    assert_eq!(detect_delimiter("a|b\n1|2\n"), '|');
    assert_eq!(detect_delimiter("a,b\n1,2\n"), ',');
    assert_eq!(detect_delimiter("just one column\nanother\n"), ',');
    assert_eq!(parse("a;b\n1;2\n", None).unwrap().delimiter, ';');
    assert_eq!(parse("a;b\n1;2\n", Some(',')).unwrap().headers, ["a;b"]);
}

#[test]
fn cleans_numbers() {
    assert_eq!(clean_number("£1,200.00").unwrap(), "1200.00");
    assert_eq!(clean_number(" $ 5 ").unwrap(), "5");
    assert_eq!(clean_number("-3.5").unwrap(), "-3.5");
    assert_eq!(clean_number("(42.00)").unwrap(), "-42.00");
    assert!(clean_number("n/a").is_err());
    assert!(clean_number("1.2.3").is_err());
    assert!(clean_number("").is_err());
}

#[test]
fn converts_dates() {
    assert_eq!(
        convert_date("18/04/2023", DateFormat::Dmy).unwrap(),
        "2023-04-18"
    );
    assert_eq!(
        convert_date("04/18/2023", DateFormat::Mdy).unwrap(),
        "2023-04-18"
    );
    assert_eq!(
        convert_date("1/2/2023 09:30", DateFormat::Dmy).unwrap(),
        "2023-02-01 09:30"
    );
    assert!(convert_date("31/02x/2023", DateFormat::Dmy).is_err());
    assert!(convert_date("32/01/2023", DateFormat::Dmy).is_err());
    assert!(convert_date("01/13/2023", DateFormat::Dmy).is_err());
    assert!(convert_date("2023", DateFormat::Dmy).is_err());
    assert!(
        convert_date("1/1/23", DateFormat::Dmy).is_err(),
        "two-digit years are ambiguous"
    );
}

#[test]
fn guesses_clean_up_from_sample_values() {
    assert!(guess(&["£1,200.00", "£350.00"]).needs_number_cleanup);
    assert!(
        !guess(&["1200", "350.5"]).needs_number_cleanup,
        "already plain numbers"
    );
    assert!(!guess(&["abc", "12"]).needs_number_cleanup);
    assert!(!guess(&["2023-04-18"]).needs_number_cleanup);
    assert_eq!(
        guess(&["18/04/2023", "01/05/2023"]).date_format,
        Some(DateFormat::Dmy)
    );
    assert_eq!(
        guess(&["01/05/2023", "02/06/2023"]).date_format,
        None,
        "could be either order"
    );
    assert_eq!(guess(&["2023-04-18"]).date_format, None);
    assert_eq!(
        guess(&["", " "]),
        Guess {
            needs_number_cleanup: false,
            date_format: None
        }
    );
}

#[test]
fn builds_inserts_with_the_mapping() {
    let p = parsed(
        "Company,Notes,MRR,Signup\nNorthwind,,\"£1,200.00\",18/04/2023\nHalden,hi,£5,01/05/2023\n",
    );
    let mut mrr = map(2, "mrr");
    mrr.clean_number = true;
    let mut date = map(3, "created_at");
    date.date_format = Some(DateFormat::Dmy);
    let skipped = ColumnMapping {
        file_index: 1,
        column: None,
        clean_number: false,
        date_format: None,
    };
    let (edits, problems) = to_inserts(
        &p,
        &[map(0, "name"), skipped, mrr.clone(), date.clone()],
        &opts(),
    );
    assert!(problems.is_empty());
    let RowEdit::Insert { values } = &edits[0] else {
        panic!()
    };
    let got: Vec<(&str, Option<&str>)> = values
        .iter()
        .map(|v| (v.column.as_str(), v.value.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ("name", Some("Northwind")),
            ("mrr", Some("1200.00")),
            ("created_at", Some("2023-04-18"))
        ]
    );

    // Empty cells: NULL by default, an empty string when asked.
    let (edits, _) = to_inserts(&p, &[map(1, "notes")], &opts());
    assert!(matches!(&edits[0], RowEdit::Insert { values } if values[0].value.is_none()));
    let (edits, _) = to_inserts(
        &p,
        &[map(1, "notes")],
        &ImportOptions {
            empty_as_null: false,
        },
    );
    assert!(
        matches!(&edits[0], RowEdit::Insert { values } if values[0].value.as_deref() == Some(""))
    );
}

#[test]
fn rows_that_cannot_be_converted_are_reported_not_imported() {
    let p = parsed("n,d\n1,18/04/2023\nx,99/99/2023\n3,05/06/2023\n");
    let mut d = map(1, "d");
    d.date_format = Some(DateFormat::Dmy);
    let (edits, problems) = to_inserts(&p, &[map(0, "n"), d], &opts());
    assert_eq!(edits.len(), 2);
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("Row 2 (line 3):") && problems[0].contains("not a date"));
}

#[test]
fn reads_files_and_falls_back_to_latin1() {
    let dir = std::env::temp_dir().join(format!("rp-import-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let utf8 = dir.join("u.csv");
    std::fs::write(&utf8, b"\xEF\xBB\xBFname\ncaf\xC3\xA9\n").unwrap();
    let (text, enc) = read_text(&utf8.to_string_lossy()).unwrap();
    assert_eq!((text.as_str(), enc), ("name\ncaf\u{e9}\n", "UTF-8"));
    let latin = dir.join("l.csv");
    std::fs::write(&latin, b"name\ncaf\xE9\n").unwrap();
    let (text, enc) = read_text(&latin.to_string_lossy()).unwrap();
    assert_eq!((text.as_str(), enc), ("name\ncaf\u{e9}\n", "Latin-1"));
    assert!(read_text(&dir.to_string_lossy()).is_err());
    assert!(read_text(&dir.join("missing.csv").to_string_lossy()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn imports_a_file_into_a_table_and_rolls_back_on_a_bad_row() {
    use crate::connection::config::Driver;
    use crate::db::{Db, drivers::sqlite, edit::plan_edits};
    let pool = sqlite::open_memory().await.unwrap();
    sqlx::query("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, mrr NUMERIC, created_at TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    let db = Db::Sqlite(pool);
    let existing = db.table_detail("main", "customers").await.unwrap();
    let p = parsed(
        "Company,MRR,Signup\nNorthwind,\"£1,200.00\",18/04/2023\nHalden,£5,01/05/2023\n,£7,02/06/2023\n",
    );
    let mut mrr = map(1, "mrr");
    mrr.clean_number = true;
    let mut date = map(2, "created_at");
    date.date_format = Some(DateFormat::Dmy);
    let (edits, problems) = to_inserts(&p, &[map(0, "name"), mrr, date], &opts());
    assert!(problems.is_empty());
    let planned = plan_edits(Driver::Sqlite, "main", "customers", &existing, &edits).unwrap();

    // The third row has an empty name (NULL) and the column is NOT NULL: nothing is imported.
    let r = db.apply_planned(&planned, true).await.unwrap();
    assert!(r.rolled_back && r.statements[2].error.is_some(), "{r:?}");
    let count = |db: &Db| {
        let db = db.clone();
        async move {
            match db.run("SELECT count(*) FROM customers", 1).await {
                crate::db::QueryRun::Ok { result } => result.rows[0][0]
                    .to_string()
                    .trim_matches('"')
                    .parse::<i64>()
                    .unwrap(),
                _ => panic!("count failed"),
            }
        }
    };
    assert_eq!(count(&db).await, 0);

    // Without that row everything goes in, converted.
    let planned = plan_edits(Driver::Sqlite, "main", "customers", &existing, &edits[..2]).unwrap();
    assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    assert_eq!(count(&db).await, 2);
    let crate::db::QueryRun::Ok { result } = db
        .run(
            "SELECT name, mrr, created_at FROM customers ORDER BY id",
            10,
        )
        .await
    else {
        panic!()
    };
    assert_eq!(result.rows[0][0].as_str(), Some("Northwind"));
    assert_eq!(result.rows[0][2].as_str(), Some("2023-04-18"));
    assert!(result.rows[0][1].to_string().contains("1200"));
}

#[test]
fn number_clean_up_refuses_what_it_would_change_the_meaning_of() {
    for v in [
        "1.200,50",
        "1,5",
        "1e5",
        "12-34",
        "1,00,000",
        "5 kg",
        "1.200.000",
    ] {
        assert!(clean_number(v).is_err(), "{v} -> {:?}", clean_number(v));
    }
    assert_eq!(clean_number("1,234,567.5").unwrap(), "1234567.5");
    assert_eq!(clean_number("-$1,000").unwrap(), "-1000");
    assert_eq!(clean_number("€ 12.50").unwrap(), "12.50");
    assert_eq!(clean_number("12 500 £").unwrap(), "12500");
    assert!(!guess(&["1.200,50", "3,75"]).needs_number_cleanup);
}
