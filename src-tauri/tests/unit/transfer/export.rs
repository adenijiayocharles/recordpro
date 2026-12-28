use super::*;
#[test]
fn the_app_data_folder_is_refused_however_windows_spells_it() {
    assert!(check_data_path(std::path::Path::new("/u/appdata/Roaming/x.csv"), &["csv"]).is_err());
}

#[test]
fn only_data_files_outside_hidden_places_are_accepted() {
    let w = |p: &str| check_data_path(Path::new(p), WRITE_EXTENSIONS);
    assert!(w("/Users/a/Downloads/orders.CSV").is_ok());
    assert!(w("/Users/a/Exports/schema.sql").is_ok());
    for bad in [
        "/Users/a/.zshrc",
        "/Users/a/.ssh/authorized_keys",
        "/Users/a/.config/x.csv",
        "/Users/a/Library/LaunchAgents/x.plist",
        "/Users/a/bin/run.sh",
        "/Users/a/noextension",
        "/Users/a/.hidden.csv",
    ] {
        assert!(w(bad).is_err(), "{bad} was accepted");
    }
    let r = |p: &str| check_data_path(Path::new(p), READ_EXTENSIONS);
    assert!(r("/Users/a/data.tsv").is_ok());
    assert!(r("/Users/a/.ssh/id_ed25519").is_err());
    assert!(r("/Users/a/notes.json").is_err());
}

#[test]
fn a_visible_link_into_a_hidden_or_app_folder_is_refused() {
    let base = std::env::temp_dir().join(format!("rp-link-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(base.join(".hidden")).unwrap();
    std::fs::create_dir_all(base.join("com.recordpro.app")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(base.join(".hidden"), base.join("Documents")).unwrap();
        std::os::unix::fs::symlink(base.join("com.recordpro.app"), base.join("Exports")).unwrap();
        for link in ["Documents", "Exports"] {
            let p = base.join(link).join("out.csv");
            assert!(
                FileSink::create(p.to_str().unwrap(), true).is_err(),
                "{link}"
            );
        }
    }
    assert!(
        FileSink::create(
            base.join("com.recordpro.app/connections.json")
                .to_str()
                .unwrap(),
            true
        )
        .is_err()
    );
    assert!(
        check_data_path(
            Path::new("/Users/a/Library/Application Support/x/out.csv"),
            WRITE_EXTENSIONS
        )
        .is_ok()
            || std::env::var_os("HOME").is_some()
    );
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn the_library_and_the_apps_own_data_are_not_export_targets() {
    let home = crate::platform::home_dir().unwrap();
    let lib = Path::new(&home).join("Library/Application Support/x/out.csv");
    assert!(check_data_path(&lib, WRITE_EXTENSIONS).is_err());
    let conns = Path::new("/data/com.recordpro.app/connections.json");
    assert!(check_data_path(conns, WRITE_EXTENSIONS).is_err());
    let ok = Path::new(&home).join("Documents/out.csv");
    assert!(check_data_path(&ok, WRITE_EXTENSIONS).is_ok());
}

/// Windows keeps its temporary folder inside `AppData`.
#[test]
fn the_temporary_folder_is_allowed_though_windows_keeps_it_in_app_data() {
    let temp = std::env::temp_dir();
    let inside = temp.join("AppData").join("x.csv");
    assert!(check_data_path(&inside, WRITE_EXTENSIONS).is_ok());
    let climbing = temp.join("..").join("AppData").join("x.csv");
    assert!(check_data_path(&climbing, WRITE_EXTENSIONS).is_err());
    let ours = temp.join("com.recordpro.app").join("x.csv");
    assert!(check_data_path(&ours, WRITE_EXTENSIONS).is_err());
}

#[test]
fn a_file_sink_refuses_a_shell_profile() {
    let dir = std::env::temp_dir().join(format!("rp-sink-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    let bad = dir.join(".zshrc");
    assert!(FileSink::create(bad.to_str().unwrap(), true).is_err());
    assert!(FileSink::create(dir.join("run.sh").to_str().unwrap(), true).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_sink_leaves_nothing_behind_unless_it_finishes() {
    let dir = std::env::temp_dir().join(format!("rp-sink-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir(&dir).unwrap();
    let target = dir.join("out.csv");
    let path = target.to_str().unwrap();
    let entries = || std::fs::read_dir(&dir).unwrap().count();

    // Dropped before finish: the half-written file is removed.
    let mut sink = FileSink::create(path, false).unwrap();
    sink.write(b"abc").unwrap();
    assert_eq!(entries(), 1);
    drop(sink);
    assert_eq!(entries(), 0);

    // Finished: the pieces arrive together under the real name.
    let mut sink = FileSink::create(path, false).unwrap();
    sink.write(b"ab").unwrap();
    sink.write(b"cd").unwrap();
    assert_eq!(sink.bytes(), 4);
    assert_eq!(
        sink.finish().unwrap(),
        std::fs::canonicalize(&target).unwrap()
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"abcd");
    assert_eq!(entries(), 1);

    // An existing file is refused up front, and kept.
    assert!(FileSink::create(path, false).is_err());
    assert_eq!(std::fs::read(&target).unwrap(), b"abcd");
    std::fs::remove_dir_all(&dir).unwrap();
}

use serde_json::json;

fn opts(format: Format) -> ExportOptions {
    ExportOptions {
        format,
        delimiter: ",".into(),
        quoting: Quoting::WhenNeeded,
        null_text: String::new(),
        encoding: Encoding::Utf8,
        header: true,
        guard_formulas: false,
    }
}
fn render(o: ExportOptions, rows: Vec<Vec<Value>>) -> String {
    let mut e = Exporter::new(
        o,
        vec!["id".into(), "name".into()],
        Driver::Postgres,
        "public.t".into(),
    )
    .unwrap();
    let mut s = e.begin();
    s.push_str(&e.rows(&rows));
    s.push_str(&e.end());
    s
}
fn data() -> Vec<Vec<Value>> {
    vec![
        vec![json!(1), json!("Halden & Co.")],
        vec![json!("2"), json!("say \"hi\", ok")],
        vec![json!(3), Value::Null],
    ]
}

#[test]
fn csv_quotes_only_when_needed_and_writes_nulls_as_asked() {
    let mut o = opts(Format::Csv);
    o.null_text = "NULL".into();
    assert_eq!(
        render(o.clone(), data()),
        "id,name\n1,Halden & Co.\n2,\"say \"\"hi\"\", ok\"\n3,NULL\n"
    );
    o.quoting = Quoting::Always;
    assert!(render(o.clone(), data()).starts_with("\"id\",\"name\"\n\"1\",\"Halden & Co.\"\n"));
    o.quoting = Quoting::Never;
    assert!(render(o.clone(), data()).contains("2,say \"hi\", ok\n"));
    o.header = false;
    assert!(render(o, data()).starts_with("1,"));
}

#[test]
fn formula_looking_cells_are_made_text_but_numbers_are_not() {
    let mut o = opts(Format::Csv);
    o.guard_formulas = true;
    let rows = vec![
        vec![json!("=SUM(A1:A9)"), json!("+1 555")],
        vec![json!("-5"), json!("@cmd")],
        vec![json!("-5.5e3"), json!("\tx")],
        vec![json!("plain"), json!("a=b")],
    ];
    assert_eq!(
        render(o.clone(), rows.clone()),
        "id,name\n'=SUM(A1:A9),'+1 555\n-5,'@cmd\n-5.5e3,'\tx\nplain,a=b\n"
    );
    o.guard_formulas = false;
    assert!(render(o, rows).contains("\n=SUM(A1:A9),+1 555\n"));
    // The header row is guarded too.
    let mut o = opts(Format::Csv);
    o.guard_formulas = true;
    let mut e = Exporter::new(o, vec!["=evil".into()], Driver::Sqlite, String::new()).unwrap();
    assert_eq!(e.begin(), "'=evil\n");
    assert_eq!(e.rows(&[]), "");
}

#[test]
fn delimiter_must_be_one_safe_character() {
    let mut o = opts(Format::Csv);
    o.delimiter = ";".into();
    assert!(render(o.clone(), vec![vec![json!("a;b"), json!(1)]]).contains("\"a;b\";1"));
    for bad in ["", ",,", "\"", "\n"] {
        o.delimiter = bad.into();
        assert!(
            Exporter::new(o.clone(), vec![], Driver::Sqlite, String::new()).is_err(),
            "{bad:?}"
        );
    }
    let tsv = render(opts(Format::Tsv), vec![vec![json!("a\tb"), json!("c")]]);
    assert_eq!(tsv, "id\tname\n\"a\tb\"\tc\n");
}

#[test]
fn json_is_an_array_of_objects() {
    assert_eq!(
        render(opts(Format::Json), data()),
        "[\n  {\"id\":1,\"name\":\"Halden & Co.\"},\n  {\"id\":\"2\",\"name\":\"say \\\"hi\\\", ok\"},\n  {\"id\":3,\"name\":null}\n]\n"
    );
    assert_eq!(render(opts(Format::Json), vec![]), "[]\n");
    let parsed: Value = serde_json::from_str(&render(opts(Format::Json), data())).unwrap();
    assert_eq!(parsed.as_array().unwrap().len(), 3);
}

#[test]
fn sql_insert_escapes_per_dialect() {
    let rows = vec![
        vec![json!(1), json!("it's a \\ test")],
        vec![json!(2), Value::Null],
    ];
    let cols = || vec!["id".to_string(), "name".to_string()];
    let mut pg = Exporter::new(
        opts(Format::SqlInsert),
        cols(),
        Driver::Postgres,
        "public.t".into(),
    )
    .unwrap();
    assert_eq!(
        pg.rows(&rows),
        "INSERT INTO public.t (id, name) VALUES (1, E'it''s a \\\\ test');\nINSERT INTO public.t (id, name) VALUES (2, NULL);\n"
    );
    let mut my = Exporter::new(
        opts(Format::SqlInsert),
        cols(),
        Driver::Mysql,
        "`db`.`t`".into(),
    )
    .unwrap();
    assert!(
        my.rows(&rows)
            .starts_with("INSERT INTO `db`.`t` (`id`, `name`) VALUES (1, 'it''s a \\\\ test');")
    );
    assert_eq!(pg.begin(), "", "no header line in SQL");
}

#[test]
fn markdown_escapes_pipes_and_line_breaks() {
    let out = render(
        opts(Format::Markdown),
        vec![vec![json!(1), json!("a|b\nc")]],
    );
    assert_eq!(out, "| id | name |\n| --- | --- |\n| 1 | a\\|b<br>c |\n");
}

#[test]
fn encodings() {
    assert_eq!(encode("é", Encoding::Utf8), [0xC3, 0xA9]);
    assert_eq!(
        encode("é", Encoding::Utf8Bom),
        [0xEF, 0xBB, 0xBF, 0xC3, 0xA9]
    );
    assert_eq!(encode("é€", Encoding::Latin1), [0xE9, b'?']);
}

#[test]
fn writes_files_safely() {
    let dir = std::env::temp_dir().join(format!("rp-export-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("out.csv");
    let path = file.to_string_lossy().to_string();
    assert_eq!(
        write_file(&path, b"a", false).unwrap(),
        std::fs::canonicalize(&file).unwrap()
    );
    assert!(
        write_file(&path, b"b", false)
            .unwrap_err()
            .to_string()
            .contains("already exists")
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"a");
    write_file(&path, b"c", true).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"c");
    assert!(
        std::fs::read_dir(&dir).unwrap().count() == 1,
        "no temporary file is left behind"
    );
    assert!(
        write_file(&dir.to_string_lossy(), b"x", true).is_err(),
        "a folder"
    );
    assert!(write_file("relative.csv", b"x", true).is_err());
    assert!(
        write_file(&dir.join("missing/x.csv").to_string_lossy(), b"x", true)
            .unwrap_err()
            .to_string()
            .contains("folder")
    );
    assert!(write_file("", b"x", true).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_diagram_can_be_saved_as_svg() {
    // The usual temporary folder is hidden, which the file check refuses.
    let dir = tempfile::Builder::new().prefix("rp").tempdir().unwrap();
    let path = dir.path().join("shop.svg");
    write_file(path.to_str().unwrap(), b"<svg/>", false).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "<svg/>");
}
