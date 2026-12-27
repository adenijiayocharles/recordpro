use super::*;
use crate::db::TableKind;
use crate::db::detail::{ColumnDetail, IndexDetail, TableStats};

fn detail() -> TableDetail {
    let col = |n: &str, keys: &[&str]| ColumnDetail {
        name: n.into(),
        data_type: "text".into(),
        keys: keys.iter().map(|k| k.to_string()).collect(),
        ..Default::default()
    };
    TableDetail {
        schema: "public".into(),
        name: "customers".into(),
        kind: TableKind::Table,
        object: Default::default(),
        columns: vec![col("id", &["PK"]), col("name", &[]), col("plan", &[])],
        indexes: vec![IndexDetail {
            name: "customers_pkey".into(),
            columns: vec!["id".into()],
            method: "btree".into(),
            unique: true,
            primary: true,
            size_bytes: None,
        }],
        foreign_keys: vec![],
        referenced_by: vec![],
        checks: vec![],
        stats: TableStats::default(),
    }
}

fn col(name: &str, ty: &str) -> AddColumn {
    AddColumn {
        name: name.into(),
        data_type: ty.into(),
        default: None,
        not_null: false,
        key: ColumnKey::None,
        comment: None,
        position: Position::Last,
        check: None,
        references: None,
    }
}
fn index(name: &str, cols: &[&str]) -> AddIndex {
    AddIndex {
        name: name.into(),
        columns: cols.iter().map(|c| c.to_string()).collect(),
        method: None,
        unique: false,
        descending: false,
        nulls_first: None,
        partial: None,
        concurrently: false,
        if_not_exists: false,
    }
}
fn sql(driver: Driver, changes: Vec<Change>) -> Vec<String> {
    plan(
        driver,
        "public",
        "customers",
        &detail(),
        &changes,
        &RefColumns::new(),
    )
    .unwrap()
    .into_iter()
    .map(|p| p.sql)
    .collect()
}
fn err(driver: Driver, changes: Vec<Change>) -> String {
    plan(
        driver,
        "public",
        "customers",
        &detail(),
        &changes,
        &RefColumns::new(),
    )
    .unwrap_err()
    .to_string()
}

#[test]
fn fragments_must_be_one_expression() {
    for ok in [
        "now()",
        "'it''s fine'",
        "0",
        "(a + b) * 2",
        "'a\\'b'",
        "\"odd name\" > 1",
        "CURRENT_TIMESTAMP",
    ] {
        assert!(check_fragment("x", ok).is_ok(), "{ok}");
    }
    for bad in [
        "1; DROP TABLE t",
        "'a;b'",
        r"'x\'; DROP TABLE t; --'",
        "1 -- x",
        "1 /* x */",
        "'open",
        "(1",
        "1)",
        "now()); DROP",
        "a\0b",
        "a\nb",
    ] {
        assert!(check_fragment("x", bad).is_err(), "{bad}");
    }
}

#[test]
fn types_are_names_with_an_optional_size() {
    for ok in [
        "bigint",
        "varchar(255)",
        "numeric(10,2)",
        "double precision",
        "timestamp with time zone",
        "int[]",
        "text",
        "myschema.mood",
    ] {
        assert!(check_type(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "1abc",
        "int; DROP TABLE t",
        "text--",
        "varchar(255",
        "int)",
        "a'b",
        "a\"b",
        "int\nx",
    ] {
        assert!(check_type(bad).is_err(), "{bad}");
    }
}

#[test]
fn postgres_add_column_with_everything() {
    let mut c = col("account_no", "bigint");
    c.default = Some("0".into());
    c.not_null = true;
    c.key = ColumnKey::Unique;
    c.comment = Some("it's the number".into());
    assert_eq!(
        sql(Driver::Postgres, vec![Change::AddColumn(c)]),
        [
            "ALTER TABLE public.customers ADD COLUMN account_no bigint DEFAULT 0 NOT NULL UNIQUE",
            "COMMENT ON COLUMN public.customers.account_no IS 'it''s the number'"
        ]
    );
}

#[test]
fn names_are_quoted_when_they_need_it() {
    let c = col("Last Login\"x", "timestamptz");
    assert_eq!(
        sql(Driver::Postgres, vec![Change::AddColumn(c.clone())]),
        ["ALTER TABLE public.customers ADD COLUMN \"Last Login\"\"x\" timestamptz"]
    );
    assert_eq!(
        sql(Driver::Mysql, vec![Change::AddColumn(c)]),
        ["ALTER TABLE `public`.`customers` ADD COLUMN `Last Login\"x` timestamptz"]
    );
}

#[test]
fn index_key_on_postgres_and_sqlite_is_a_separate_statement() {
    let mut c = col("region", "text");
    c.key = ColumnKey::Index;
    let pg = sql(Driver::Postgres, vec![Change::AddColumn(c.clone())]);
    assert_eq!(
        pg,
        [
            "ALTER TABLE public.customers ADD COLUMN region text",
            "CREATE INDEX customers_region_idx ON public.customers (region)"
        ]
    );
    let lite = sql(Driver::Sqlite, vec![Change::AddColumn(c)]);
    assert_eq!(
        lite,
        [
            "ALTER TABLE \"customers\" ADD COLUMN \"region\" text",
            "CREATE INDEX \"customers_region_idx\" ON \"customers\" (\"region\")"
        ]
    );
}

#[test]
fn mysql_puts_position_comment_and_key_in_one_statement() {
    let mut c = col("region", "varchar(20)");
    c.not_null = true;
    c.default = Some("'eu'".into());
    c.comment = Some("a\\b'c".into());
    c.position = Position::After("name".into());
    c.key = ColumnKey::Unique;
    assert_eq!(
        sql(Driver::Mysql, vec![Change::AddColumn(c)]),
        [
            "ALTER TABLE `public`.`customers` ADD COLUMN `region` varchar(20) NOT NULL DEFAULT 'eu' COMMENT 'a\\\\b''c' AFTER `name`, ADD UNIQUE KEY (`region`)"
        ]
    );
    let mut first = col("x", "int");
    first.position = Position::First;
    assert!(sql(Driver::Mysql, vec![Change::AddColumn(first)])[0].ends_with(" FIRST"));
}

#[test]
fn dialect_limits_are_reported() {
    let mut after = col("x", "int");
    after.position = Position::First;
    assert!(err(Driver::Postgres, vec![Change::AddColumn(after.clone())]).contains("at the end"));
    assert!(err(Driver::Sqlite, vec![Change::AddColumn(after)]).contains("at the end"));
    let mut nn = col("x", "int");
    nn.not_null = true;
    assert!(err(Driver::Sqlite, vec![Change::AddColumn(nn.clone())]).contains("default"));
    nn.default = Some("0".into());
    assert!(sql(Driver::Sqlite, vec![Change::AddColumn(nn)])[0].ends_with("NOT NULL DEFAULT 0"));
    let mut pk = col("x", "int");
    pk.key = ColumnKey::PrimaryKey;
    assert!(err(Driver::Sqlite, vec![Change::AddColumn(pk)]).contains("primary key"));
    let mut cm = col("x", "int");
    cm.comment = Some("c".into());
    assert!(err(Driver::Sqlite, vec![Change::AddColumn(cm)]).contains("comments"));
}

#[test]
fn existing_names_and_keys_are_refused() {
    assert!(
        err(
            Driver::Postgres,
            vec![Change::AddColumn(col("name", "text"))]
        )
        .contains("already has a column")
    );
    assert!(
        err(Driver::Mysql, vec![Change::AddColumn(col("NAME", "text"))])
            .contains("already has a column"),
        "MySQL names ignore case"
    );
    assert!(
        sql(
            Driver::Postgres,
            vec![Change::AddColumn(col("NAME", "text"))]
        )[0]
        .contains("\"NAME\""),
        "PostgreSQL names do not"
    );
    let mut pk = col("x", "int");
    pk.key = ColumnKey::PrimaryKey;
    assert!(
        err(Driver::Postgres, vec![Change::AddColumn(pk)]).contains("already has a primary key")
    );
    assert!(
        err(
            Driver::Postgres,
            vec![Change::AddIndex(index("customers_pkey", &["name"]))]
        )
        .contains("already exists")
    );
    assert!(
        err(
            Driver::Postgres,
            vec![Change::AddColumn(col("a", "int; DROP TABLE x"))]
        )
        .contains("not a type")
    );
    let mut bad = col("a", "int");
    bad.default = Some("1; DROP TABLE x".into());
    assert!(err(Driver::Postgres, vec![Change::AddColumn(bad)]).contains("default"));
    assert!(err(Driver::Postgres, vec![Change::AddColumn(col("", "int"))]).contains("empty"));
    assert!(
        err(
            Driver::Postgres,
            vec![Change::AddColumn(col("a\nb", "int"))]
        )
        .contains("control")
    );
}

#[test]
fn changes_see_the_ones_before_them_and_errors_name_the_change() {
    let changes = vec![
        Change::AddColumn(col("region", "text")),
        Change::AddIndex(index("customers_region_idx", &["region", "plan"])),
    ];
    assert_eq!(
        sql(Driver::Postgres, changes.clone()),
        [
            "ALTER TABLE public.customers ADD COLUMN region text",
            "CREATE INDEX customers_region_idx ON public.customers (region, plan)"
        ]
    );
    let e = err(Driver::Postgres, vec![changes[1].clone()]);
    assert!(
        e.starts_with("Change 1:") && e.contains("no column region"),
        "{e}"
    );
    let twice = vec![
        Change::AddColumn(col("z", "int")),
        Change::AddColumn(col("z", "int")),
    ];
    assert!(err(Driver::Postgres, twice).starts_with("Change 2:"));
}

#[test]
fn postgres_index_options() {
    let mut ix = index("customers_plan_idx", &["plan", "name"]);
    ix.method = Some("BTREE".into());
    ix.unique = true;
    ix.descending = true;
    ix.nulls_first = Some(false);
    ix.partial = Some("plan <> 'free'".into());
    ix.if_not_exists = true;
    assert_eq!(
        sql(Driver::Postgres, vec![Change::AddIndex(ix)]),
        [
            "CREATE UNIQUE INDEX IF NOT EXISTS customers_plan_idx ON public.customers USING btree (plan DESC NULLS LAST, name DESC NULLS LAST) WHERE plan <> 'free'"
        ]
    );
    let mut plain = index("i", &["plan"]);
    plain.nulls_first = Some(false); // the default for ascending: not written
    assert_eq!(
        sql(Driver::Postgres, vec![Change::AddIndex(plain)]),
        ["CREATE INDEX i ON public.customers (plan)"]
    );
    let mut conc = index("i", &["plan"]);
    conc.concurrently = true;
    let p = plan(
        Driver::Postgres,
        "public",
        "customers",
        &detail(),
        &[Change::AddIndex(conc)],
        &RefColumns::new(),
    )
    .unwrap();
    assert!(p[0].sql.starts_with("CREATE INDEX CONCURRENTLY") && p[0].no_transaction);
    let mut m = index("i", &["plan"]);
    m.method = Some("btree; DROP".into());
    assert!(
        err(Driver::Postgres, vec![Change::AddIndex(m)]).contains("not a PostgreSQL index method")
    );
    let mut w = index("i", &["plan"]);
    w.partial = Some("1; DROP TABLE x".into());
    assert!(err(Driver::Postgres, vec![Change::AddIndex(w)]).contains("condition"));
    assert!(
        err(Driver::Postgres, vec![Change::AddIndex(index("i", &[]))]).contains("at least one")
    );
    assert!(
        err(
            Driver::Postgres,
            vec![Change::AddIndex(index("i", &["plan", "plan"]))]
        )
        .contains("twice")
    );
}

#[test]
fn mysql_and_sqlite_index_limits() {
    let mut p = index("i", &["plan"]);
    p.partial = Some("plan > 1".into());
    assert!(err(Driver::Mysql, vec![Change::AddIndex(p.clone())]).contains("partial"));
    assert!(sql(Driver::Sqlite, vec![Change::AddIndex(p)])[0].ends_with("WHERE plan > 1"));
    let mut h = index("i", &["plan"]);
    h.method = Some("hash".into());
    assert!(
        sql(Driver::Mysql, vec![Change::AddIndex(h.clone())])[0].ends_with("(`plan`) USING HASH")
    );
    assert!(err(Driver::Sqlite, vec![Change::AddIndex(h)]).contains("btree"));
    let mut c = index("i", &["plan"]);
    c.concurrently = true;
    assert!(err(Driver::Mysql, vec![Change::AddIndex(c.clone())]).contains("CONCURRENTLY"));
    assert!(err(Driver::Sqlite, vec![Change::AddIndex(c)]).contains("CONCURRENTLY"));
}

#[test]
fn views_cannot_be_changed() {
    let mut d = detail();
    d.kind = TableKind::View;
    assert!(
        plan(
            Driver::Postgres,
            "public",
            "v",
            &d,
            &[Change::AddColumn(col("a", "int"))],
            &RefColumns::new()
        )
        .is_err()
    );
}

#[test]
fn changes_deserialize_from_the_front_end_shape() {
    let c: Vec<Change> = serde_json::from_str(
        r#"[{"kind":"add_column","name":"a","data_type":"int","key":"primary_key","position":{"at":"after","column":"id"}},
            {"kind":"add_index","name":"i","columns":["a"]}]"#,
    )
    .unwrap();
    assert!(
        matches!(&c[0], Change::AddColumn(a) if a.key == ColumnKey::PrimaryKey && a.position == Position::After("id".into()))
    );
    assert!(matches!(&c[1], Change::AddIndex(i) if i.columns == ["a"]));
    assert!(
        serde_json::from_str::<Vec<Change>>(r#"[{"kind":"drop_database","name":"x"}]"#).is_err()
    );
}

// ---- execution ----

async fn lite() -> (crate::db::Db, SqlitePool) {
    let pool = crate::db::drivers::sqlite::open_memory().await.unwrap();
    sqlx::query("CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT, plan TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    (crate::db::Db::Sqlite(pool.clone()), pool)
}

#[tokio::test]
async fn sqlite_applies_in_one_transaction_and_rolls_everything_back_on_failure() {
    let (db, pool) = lite().await;
    let existing = db.table_detail("main", "customers").await.unwrap();
    let ok = plan(
        Driver::Sqlite,
        "main",
        "customers",
        &existing,
        &[
            Change::AddColumn(col("region", "text")),
            Change::AddIndex(index("customers_region", &["region"])),
        ],
        &RefColumns::new(),
    )
    .unwrap();
    let report = db.apply_planned(&ok, true).await.unwrap();
    assert!(
        report.committed
            && !report.rolled_back
            && report.statements.iter().all(|s| s.ran && s.error.is_none())
    );
    let after = db.table_detail("main", "customers").await.unwrap();
    assert!(
        after.columns.iter().any(|c| c.name == "region")
            && after.indexes.iter().any(|i| i.name == "customers_region")
    );

    // The second statement fails, so the first is undone as well.
    let bad = vec![
        Planned {
            sql: "ALTER TABLE \"customers\" ADD COLUMN \"extra\" text".into(),
            label: "ALTER TABLE".into(),
            change: 0,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
        Planned {
            sql: "CREATE INDEX nope ON missing_table (x)".into(),
            label: "CREATE INDEX".into(),
            change: 1,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
    ];
    let report = db.apply_planned(&bad, true).await.unwrap();
    assert!(report.rolled_back && !report.committed);
    assert!(report.statements[1].error.is_some() && report.statements.iter().all(|s| !s.ran));
    let still = db.table_detail("main", "customers").await.unwrap();
    assert!(
        !still.columns.iter().any(|c| c.name == "extra"),
        "rolled back"
    );
    sqlx::query("INSERT INTO customers (name) VALUES ('usable after rollback')")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn without_a_transaction_earlier_statements_stay_and_the_run_stops() {
    let (db, _) = lite().await;
    let stmts = vec![
        Planned {
            sql: "ALTER TABLE \"customers\" ADD COLUMN \"a\" text".into(),
            label: "ALTER TABLE".into(),
            change: 0,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
        Planned {
            sql: "THIS IS NOT SQL".into(),
            label: "ALTER TABLE".into(),
            change: 1,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
        Planned {
            sql: "ALTER TABLE \"customers\" ADD COLUMN \"b\" text".into(),
            label: "ALTER TABLE".into(),
            change: 2,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
    ];
    let report = db.apply_planned(&stmts, false).await.unwrap();
    assert!(!report.committed && !report.rolled_back);
    assert_eq!(
        report.statements.iter().map(|s| s.ran).collect::<Vec<_>>(),
        [true, false, false]
    );
    let d = db.table_detail("main", "customers").await.unwrap();
    assert!(d.columns.iter().any(|c| c.name == "a") && !d.columns.iter().any(|c| c.name == "b"));
}

// ---- live servers ----

#[tokio::test]
async fn live_postgres_apply() {
    use crate::db::drivers::postgres::connect;
    let Ok(host) = std::env::var("RECORDPRO_TEST_PG_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "pg-change".into(),
        "pg-change".into(),
        String::new(),
    );
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "5432").parse().unwrap();
    c.user = var("USER", "postgres");
    c.database = var("DB", "postgres");
    let pool = connect(
        &c,
        std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
        None,
    )
    .await
    .unwrap();
    for s in [
        "DROP SCHEMA IF EXISTS rp_change CASCADE",
        "CREATE SCHEMA rp_change",
        "CREATE TABLE rp_change.t (id bigint PRIMARY KEY, name text)",
    ] {
        sqlx::raw_sql(AssertSqlSafe(s.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    let db = crate::db::Db::Postgres(pool);
    let existing = db.table_detail("rp_change", "t").await.unwrap();
    let mut acct = col("account_no", "bigint");
    acct.default = Some("0".into());
    acct.not_null = true;
    acct.key = ColumnKey::Unique;
    acct.comment = Some("it's a number".into());
    let mut region = col("region", "text");
    region.key = ColumnKey::Index;
    let mut ix = index("t_name_region_idx", &["name", "region"]);
    ix.partial = Some("name IS NOT NULL".into());
    ix.descending = true;
    let planned = plan(
        Driver::Postgres,
        "rp_change",
        "t",
        &existing,
        &[
            Change::AddColumn(acct),
            Change::AddColumn(region),
            Change::AddIndex(ix),
        ],
        &RefColumns::new(),
    )
    .unwrap();
    let report = db.apply_planned(&planned, true).await.unwrap();
    assert!(report.committed, "{report:?}");
    let d = db.table_detail("rp_change", "t").await.unwrap();
    let by = |n: &str| d.columns.iter().find(|c| c.name == n).unwrap().clone();
    assert!(by("account_no").not_null && by("account_no").keys.contains(&"UQ".to_string()));
    assert_eq!(by("account_no").comment.as_deref(), Some("it's a number"));
    assert!(by("region").keys.contains(&"IDX".to_string()));
    assert!(d.indexes.iter().any(|i| i.name == "t_name_region_idx"));

    // A failing statement undoes the ones before it.
    let bad = vec![
        Planned {
            sql: "ALTER TABLE rp_change.t ADD COLUMN gone text".into(),
            label: "ALTER TABLE".into(),
            change: 0,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
        Planned {
            sql: "ALTER TABLE rp_change.t ADD COLUMN gone text".into(),
            label: "ALTER TABLE".into(),
            change: 1,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
    ];
    let r = db.apply_planned(&bad, true).await.unwrap();
    assert!(
        r.rolled_back
            && r.statements[1]
                .error
                .as_deref()
                .unwrap()
                .contains("already exists")
    );
    assert!(
        !db.table_detail("rp_change", "t")
            .await
            .unwrap()
            .columns
            .iter()
            .any(|c| c.name == "gone")
    );

    // CONCURRENTLY is refused inside a transaction and works outside one.
    let mut conc = index("t_conc_idx", &["name"]);
    conc.concurrently = true;
    let existing = db.table_detail("rp_change", "t").await.unwrap();
    let p = plan(
        Driver::Postgres,
        "rp_change",
        "t",
        &existing,
        &[Change::AddIndex(conc)],
        &RefColumns::new(),
    )
    .unwrap();
    assert!(db.apply_planned(&p, true).await.is_err());
    assert!(db.apply_planned(&p, false).await.unwrap().committed);
}

#[tokio::test]
async fn live_mysql_apply() {
    use crate::db::drivers::mysql::connect;
    let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "my-change".into(),
        "my-change".into(),
        String::new(),
    );
    c.driver = Driver::Mysql;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "3306").parse().unwrap();
    c.user = var("USER", "root");
    c.database = var("DB", "rp_test");
    let db_name = c.database.clone();
    let pool = connect(
        &c,
        std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
            .as_deref(),
        None,
    )
    .await
    .unwrap();
    for s in [
        "DROP TABLE IF EXISTS rp_change",
        "CREATE TABLE rp_change (id BIGINT PRIMARY KEY, name VARCHAR(40))",
    ] {
        sqlx::raw_sql(AssertSqlSafe(s.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    let db = crate::db::Db::MySql(pool);
    let existing = db.table_detail(&db_name, "rp_change").await.unwrap();
    let mut acct = col("account_no", "bigint");
    acct.default = Some("0".into());
    acct.not_null = true;
    acct.key = ColumnKey::Unique;
    acct.comment = Some("it's a \\ number".into());
    acct.position = Position::After("id".into());
    let ix = index("rp_change_name_idx", &["name", "account_no"]);
    let planned = plan(
        Driver::Mysql,
        &db_name,
        "rp_change",
        &existing,
        &[Change::AddColumn(acct), Change::AddIndex(ix)],
        &RefColumns::new(),
    )
    .unwrap();
    let report = db.apply_planned(&planned, true).await.unwrap();
    assert!(report.committed && report.note.is_some(), "{report:?}");
    let d = db.table_detail(&db_name, "rp_change").await.unwrap();
    assert_eq!(d.columns[1].name, "account_no", "placed after id");
    assert_eq!(d.columns[1].comment.as_deref(), Some("it's a \\ number"));
    assert!(d.columns[1].keys.contains(&"UQ".to_string()));
    assert!(
        d.indexes
            .iter()
            .any(|i| i.name == "rp_change_name_idx" && i.columns == ["name", "account_no"])
    );

    let bad = vec![
        Planned {
            sql: format!("ALTER TABLE `{db_name}`.`rp_change` ADD COLUMN extra INT"),
            label: "ALTER TABLE".into(),
            change: 0,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
        Planned {
            sql: format!("ALTER TABLE `{db_name}`.`rp_change` ADD COLUMN extra INT"),
            label: "ALTER TABLE".into(),
            change: 1,
            no_transaction: false,
            guard: None,
            destructive: false,
        },
    ];
    let r = db.apply_planned(&bad, true).await.unwrap();
    assert!(
        !r.committed && r.statements[0].ran && r.statements[1].error.is_some(),
        "the first statement stays: MySQL cannot roll back DDL"
    );
}

// ---- constraints, drops, renames ----

fn refs() -> RefColumns {
    let mut r = RefColumns::new();
    r.insert("public.plans".into(), vec!["id".into(), "code".into()]);
    r
}
fn run_plan(driver: Driver, changes: Vec<Change>) -> AppResult<Vec<Planned>> {
    plan(driver, "public", "customers", &detail(), &changes, &refs())
}
fn fk(table: &str, column: &str) -> Reference {
    Reference {
        schema: None,
        table: table.into(),
        column: column.into(),
        on_delete: None,
        on_update: None,
    }
}

#[test]
fn check_and_foreign_key_columns_per_dialect() {
    let mut c = col("plan_id", "bigint");
    c.check = Some("plan_id > 0".into());
    let mut r = fk("plans", "id");
    r.on_delete = Some("set null".into());
    r.on_update = Some("no action".into());
    c.references = Some(r);
    let pg = run_plan(Driver::Postgres, vec![Change::AddColumn(c.clone())]).unwrap();
    assert_eq!(
        pg[0].sql,
        "ALTER TABLE public.customers ADD COLUMN plan_id bigint CHECK (plan_id > 0) REFERENCES public.plans (id) ON DELETE SET NULL"
    );
    let my = run_plan(Driver::Mysql, vec![Change::AddColumn(c)]).unwrap();
    assert_eq!(
        my[0].sql,
        "ALTER TABLE `public`.`customers` ADD COLUMN `plan_id` bigint CHECK (plan_id > 0), ADD FOREIGN KEY (`plan_id`) REFERENCES `public`.`plans` (`id`) ON DELETE SET NULL"
    );
    assert!(!pg[0].destructive);
}

#[test]
fn foreign_keys_must_point_at_something_real() {
    let with = |t: &str, col_: &str| {
        let mut c = col("p", "bigint");
        c.references = Some(fk(t, col_));
        run_plan(Driver::Postgres, vec![Change::AddColumn(c)])
    };
    assert!(with("plans", "id").is_ok());
    assert!(
        with("nope", "id")
            .unwrap_err()
            .to_string()
            .contains("no table")
    );
    assert!(
        with("plans", "zzz")
            .unwrap_err()
            .to_string()
            .contains("no column")
    );
    // The table itself is always known.
    let mut me = col("parent_id", "bigint");
    me.references = Some(fk("customers", "id"));
    assert!(run_plan(Driver::Postgres, vec![Change::AddColumn(me)]).is_ok());
    let mut bad = col("p", "bigint");
    let mut r = fk("plans", "id");
    r.on_delete = Some("cascade; drop table x".into());
    bad.references = Some(r);
    assert!(
        run_plan(Driver::Postgres, vec![Change::AddColumn(bad)])
            .unwrap_err()
            .to_string()
            .contains("not a foreign key action")
    );
    let mut chk = col("p", "int");
    chk.check = Some("p > 0); DROP TABLE x; --".into());
    assert!(run_plan(Driver::Postgres, vec![Change::AddColumn(chk)]).is_err());
    assert_eq!(
        referenced_tables(
            Driver::Postgres,
            "public",
            &[Change::AddColumn({
                let mut c = col("p", "int");
                c.references = Some(fk("plans", "id"));
                c
            })]
        ),
        [("public".to_string(), "plans".to_string())]
    );
}

#[test]
fn drops_renames_and_type_changes_are_marked_destructive() {
    let p = run_plan(
        Driver::Postgres,
        vec![
            Change::RenameColumn {
                from: "plan".into(),
                to: "tier".into(),
            },
            Change::SetType {
                name: "tier".into(),
                data_type: "varchar(20)".into(),
                using: Some("tier::varchar".into()),
            },
            Change::DropColumn {
                name: "name".into(),
            },
        ],
    )
    .unwrap();
    assert_eq!(
        p.iter().map(|p| p.sql.as_str()).collect::<Vec<_>>(),
        [
            "ALTER TABLE public.customers RENAME COLUMN plan TO tier",
            "ALTER TABLE public.customers ALTER COLUMN tier TYPE varchar(20) USING tier::varchar",
            "ALTER TABLE public.customers DROP COLUMN name"
        ]
    );
    assert!(p.iter().all(|p| p.destructive));
}

#[test]
fn drops_and_renames_are_checked_against_the_table() {
    let e = |c: Change| run_plan(Driver::Postgres, vec![c]).unwrap_err().to_string();
    assert!(e(Change::DropColumn { name: "zzz".into() }).contains("no column"));
    assert!(
        e(Change::DropColumn { name: "id".into() }).contains("customers_pkey uses column id"),
        "an index uses it"
    );
    assert!(
        e(Change::RenameColumn {
            from: "plan".into(),
            to: "name".into()
        })
        .contains("already a column")
    );
    assert!(
        e(Change::RenameColumn {
            from: "zzz".into(),
            to: "a".into()
        })
        .contains("no column")
    );
    assert!(
        e(Change::RenameColumn {
            from: "plan".into(),
            to: "".into()
        })
        .contains("empty")
    );
    assert!(
        e(Change::DropIndex {
            name: "customers_pkey".into()
        })
        .contains("primary key")
    );
    assert!(e(Change::DropIndex { name: "zzz".into() }).contains("no index"));
    assert!(
        e(Change::SetType {
            name: "plan".into(),
            data_type: "int; x".into(),
            using: None
        })
        .contains("not a type")
    );
    assert!(
        e(Change::SetType {
            name: "plan".into(),
            data_type: "int".into(),
            using: Some("1; DROP".into())
        })
        .contains("USING")
    );
    for d in [Driver::Mysql, Driver::Sqlite] {
        let r = run_plan(
            d,
            vec![Change::SetType {
                name: "plan".into(),
                data_type: "int".into(),
                using: None,
            }],
        );
        assert!(
            r.unwrap_err()
                .to_string()
                .contains("only available for PostgreSQL")
        );
    }
}

#[test]
fn later_changes_see_earlier_drops_and_renames() {
    // Rename, then index the new name; drop an index, then reuse its name.
    let mut d = detail();
    d.indexes.push(IndexDetail {
        name: "customers_plan_idx".into(),
        columns: vec!["plan".into()],
        method: "btree".into(),
        unique: false,
        primary: false,
        size_bytes: None,
    });
    let ok = plan(
        Driver::Postgres,
        "public",
        "customers",
        &d,
        &[
            Change::DropIndex {
                name: "customers_plan_idx".into(),
            },
            Change::RenameColumn {
                from: "plan".into(),
                to: "tier".into(),
            },
            Change::AddIndex(index("customers_plan_idx", &["tier"])),
            Change::DropColumn {
                name: "name".into(),
            },
        ],
        &RefColumns::new(),
    )
    .unwrap();
    assert_eq!(ok[0].sql, "DROP INDEX public.customers_plan_idx");
    assert!(ok[2].sql.ends_with("(tier)") && !ok[2].destructive);
    // Dropping a renamed column is blocked by the index that follows the rename.
    let blocked = plan(
        Driver::Postgres,
        "public",
        "customers",
        &d,
        &[
            Change::RenameColumn {
                from: "plan".into(),
                to: "tier".into(),
            },
            Change::DropColumn {
                name: "tier".into(),
            },
        ],
        &RefColumns::new(),
    );
    assert!(
        blocked
            .unwrap_err()
            .to_string()
            .contains("customers_plan_idx uses column tier")
    );
    assert_eq!(
        plan(
            Driver::Mysql,
            "db",
            "customers",
            &d,
            &[Change::DropIndex {
                name: "customers_plan_idx".into()
            }],
            &RefColumns::new()
        )
        .unwrap()[0]
            .sql,
        "DROP INDEX `customers_plan_idx` ON `db`.`customers`"
    );
}

#[test]
fn destructive_changes_deserialize_and_unknown_kinds_still_fail() {
    let c: Vec<Change> = serde_json::from_str(
        r#"[{"kind":"drop_column","name":"a"},{"kind":"drop_index","name":"i"},{"kind":"rename_column","from":"a","to":"b"},{"kind":"change_type","name":"a","data_type":"int"}]"#,
    )
    .unwrap();
    assert_eq!(c.len(), 4);
    assert!(
        serde_json::from_str::<Vec<Change>>(r#"[{"kind":"drop_database","name":"a"}]"#).is_err()
    );
}

#[tokio::test]
async fn sqlite_drop_rename_and_constraints_run() {
    let (db, _) = lite().await;
    sqlx::query("CREATE TABLE plans (id INTEGER PRIMARY KEY)")
        .execute(match &db {
            crate::db::Db::Sqlite(p) => p,
            _ => unreachable!(),
        })
        .await
        .unwrap();
    let mut refs = RefColumns::new();
    refs.insert("plans".into(), vec!["id".into()]);
    let existing = db.table_detail("main", "customers").await.unwrap();
    let mut c = col("plan_id", "integer");
    c.check = Some("plan_id > 0".into());
    c.references = Some(fk("plans", "id"));
    let p = plan(
        Driver::Sqlite,
        "main",
        "customers",
        &existing,
        &[
            Change::AddColumn(c),
            Change::RenameColumn {
                from: "plan".into(),
                to: "tier".into(),
            },
            Change::AddIndex(index("c_tier", &["tier"])),
        ],
        &refs,
    )
    .unwrap();
    let r = db.apply_planned(&p, true).await.unwrap();
    assert!(r.committed, "{r:?}");
    let d = db.table_detail("main", "customers").await.unwrap();
    assert!(
        d.columns.iter().any(|c| c.name == "tier") && d.columns.iter().any(|c| c.name == "plan_id")
    );
    assert!(d.foreign_keys.iter().any(|f| f.to_table == "plans"));
    let existing = d;
    let p = plan(
        Driver::Sqlite,
        "main",
        "customers",
        &existing,
        &[
            Change::DropIndex {
                name: "c_tier".into(),
            },
            Change::DropColumn {
                name: "name".into(),
            },
        ],
        &refs,
    )
    .unwrap();
    assert!(p.iter().all(|p| p.destructive));
    assert!(db.apply_planned(&p, true).await.unwrap().committed);
    let d = db.table_detail("main", "customers").await.unwrap();
    assert!(
        !d.columns.iter().any(|c| c.name == "name")
            && !d.indexes.iter().any(|i| i.name == "c_tier")
    );
}

// ---- row edits ----

use crate::db::edit::{RowEdit, Value, plan_edits};

fn val(c: &str, v: Option<&str>) -> Value {
    Value {
        column: c.into(),
        value: v.map(str::to_string),
        kind: Default::default(),
    }
}

/// Insert, update and delete through the planner, then a failing batch that must change nothing.
async fn exercise_edits(db: &crate::db::Db, driver: Driver, schema: &str, table: &str) {
    let id = |n: &str| vec![val("id", Some(n))];
    let existing = db.table_detail(schema, table).await.unwrap();
    let edits = vec![
        RowEdit::Insert {
            values: vec![val("id", Some("1")), val("name", Some("it's \\ me"))],
        },
        RowEdit::Insert {
            values: vec![val("id", Some("2")), val("name", None)],
        },
        RowEdit::Update {
            key: id("2"),
            set: vec![val("name", Some("two"))],
            expect: vec![],
        },
        RowEdit::Delete { key: id("1") },
    ];
    let planned = plan_edits(driver, schema, table, &existing, &edits).unwrap();
    let r = db.apply_planned(&planned, true).await.unwrap();
    assert!(r.committed, "{r:?}");
    let q = |sql: String| async move {
        match db.run(&sql, 10).await {
            crate::db::QueryRun::Ok { result } => result.rows,
            crate::db::QueryRun::Error { error } => panic!("{}", error.message),
        }
    };
    let qt = crate::db::change::qualified(driver, schema, table);
    let rows = q(format!("SELECT id, name FROM {qt} ORDER BY id")).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][1].as_str(), Some("two"));

    // The odd value survives a round trip.
    let p = plan_edits(
        driver,
        schema,
        table,
        &existing,
        &[RowEdit::Update {
            key: id("2"),
            set: vec![val("name", Some("it's \\ me"))],
            expect: vec![],
        }],
    )
    .unwrap();
    assert!(db.apply_planned(&p, true).await.unwrap().committed);
    let rows = q(format!("SELECT name FROM {qt} WHERE id = 2")).await;
    assert_eq!(rows[0][0].as_str(), Some("it's \\ me"));

    // A delete of a row that is gone fails, and the earlier statement in the batch is undone.
    let bad = plan_edits(
        driver,
        schema,
        table,
        &existing,
        &[
            RowEdit::Insert {
                values: vec![val("id", Some("3")), val("name", Some("x"))],
            },
            RowEdit::Delete { key: id("999") },
        ],
    )
    .unwrap();
    let r = db.apply_planned(&bad, true).await.unwrap();
    assert!(
        r.rolled_back && r.statements[1].error.as_deref().unwrap().contains("no row"),
        "{r:?}"
    );
    assert_eq!(
        q(format!("SELECT id FROM {qt}")).await.len(),
        1,
        "the insert was rolled back"
    );
}

#[tokio::test]
async fn sqlite_row_edits() {
    let pool = crate::db::drivers::sqlite::open_memory().await.unwrap();
    sqlx::query("CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    exercise_edits(
        &crate::db::Db::Sqlite(pool),
        Driver::Sqlite,
        "main",
        "people",
    )
    .await;
}

#[tokio::test]
async fn live_postgres_row_edits() {
    let Ok(host) = std::env::var("RECORDPRO_TEST_PG_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "pg-edit".into(),
        "pg-edit".into(),
        String::new(),
    );
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "5432").parse().unwrap();
    c.user = var("USER", "postgres");
    c.database = var("DB", "postgres");
    let pool = crate::db::drivers::postgres::connect(
        &c,
        std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
        None,
    )
    .await
    .unwrap();
    for s in [
        "DROP SCHEMA IF EXISTS rp_edit CASCADE",
        "CREATE SCHEMA rp_edit",
        "CREATE TABLE rp_edit.people (id bigint PRIMARY KEY, name text)",
    ] {
        sqlx::raw_sql(AssertSqlSafe(s.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    exercise_edits(
        &crate::db::Db::Postgres(pool),
        Driver::Postgres,
        "rp_edit",
        "people",
    )
    .await;
}

#[tokio::test]
async fn live_mysql_row_edits() {
    let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "my-edit".into(),
        "my-edit".into(),
        String::new(),
    );
    c.driver = Driver::Mysql;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "3306").parse().unwrap();
    c.user = var("USER", "root");
    c.database = var("DB", "rp_test");
    let db_name = c.database.clone();
    let pool = crate::db::drivers::mysql::connect(
        &c,
        std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
            .as_deref(),
        None,
    )
    .await
    .unwrap();
    for s in [
        "DROP TABLE IF EXISTS rp_people",
        "CREATE TABLE rp_people (id BIGINT PRIMARY KEY, name VARCHAR(40)) ENGINE=InnoDB",
    ] {
        sqlx::raw_sql(AssertSqlSafe(s.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    exercise_edits(
        &crate::db::Db::MySql(pool),
        Driver::Mysql,
        &db_name,
        "rp_people",
    )
    .await;
}

// ---- live: constraints, drops, renames ----

async fn exercise_destructive(
    db: &crate::db::Db,
    driver: Driver,
    schema: &str,
    table: &str,
    parent: &str,
) {
    let existing = db.table_detail(schema, table).await.unwrap();
    let mut refs = RefColumns::new();
    refs.insert(
        crate::db::change::ref_key(driver, Some(schema), schema, parent),
        vec!["id".into()],
    );
    let mut c = col("parent_id", "bigint");
    c.check = Some("parent_id > 0".into());
    let mut r = fk(parent, "id");
    r.schema = Some(schema.into());
    r.on_delete = Some("cascade".into());
    c.references = Some(r);
    let planned = plan(
        driver,
        schema,
        table,
        &existing,
        &[
            Change::AddColumn(c),
            Change::AddIndex(index("t_name_idx", &["name"])),
        ],
        &refs,
    )
    .unwrap();
    let rep = db.apply_planned(&planned, true).await.unwrap();
    assert!(rep.committed, "{rep:?}");
    let d = db.table_detail(schema, table).await.unwrap();
    assert!(
        d.foreign_keys
            .iter()
            .any(|f| f.to_table == parent && f.on_delete.to_uppercase().contains("CASCADE")),
        "{:?}",
        d.foreign_keys
    );
    assert!(
        !d.checks.is_empty() || driver == Driver::Mysql,
        "the CHECK exists"
    );

    // Rename, drop the index, drop the column: each is destructive.
    let mut steps = vec![Change::RenameColumn {
        from: "name".into(),
        to: "label".into(),
    }];
    steps.insert(
        0,
        Change::DropIndex {
            name: "t_name_idx".into(),
        },
    );
    if driver == Driver::Postgres {
        steps.push(Change::SetType {
            name: "label".into(),
            data_type: "varchar(50)".into(),
            using: None,
        });
    }
    // MySQL keeps an index (and the foreign key) on parent_id, which must be dropped first.
    let dropped_fk_column = driver != Driver::Mysql;
    if dropped_fk_column {
        steps.push(Change::DropColumn {
            name: "parent_id".into(),
        });
    }
    let planned = plan(driver, schema, table, &d, &steps, &refs).unwrap();
    assert!(planned.iter().all(|p| p.destructive));
    let rep = db.apply_planned(&planned, true).await.unwrap();
    assert!(rep.committed, "{rep:?}");
    let d = db.table_detail(schema, table).await.unwrap();
    let names: Vec<_> = d.columns.iter().map(|c| c.name.as_str()).collect();
    assert!(
        names.contains(&"label")
            && !names.contains(&"name")
            && names.contains(&"parent_id") != dropped_fk_column,
        "{names:?}"
    );
    assert!(!d.indexes.iter().any(|i| i.name == "t_name_idx"));
    if driver == Driver::Postgres {
        assert!(
            d.columns
                .iter()
                .find(|c| c.name == "label")
                .unwrap()
                .data_type
                .contains("character varying")
        );
    }
}

#[tokio::test]
async fn live_postgres_destructive() {
    let Ok(host) = std::env::var("RECORDPRO_TEST_PG_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "pg-d".into(),
        "pg-d".into(),
        String::new(),
    );
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "5432").parse().unwrap();
    c.user = var("USER", "postgres");
    c.database = var("DB", "postgres");
    let pool = crate::db::drivers::postgres::connect(
        &c,
        std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
        None,
    )
    .await
    .unwrap();
    for s in [
        "DROP SCHEMA IF EXISTS rp_destroy CASCADE",
        "CREATE SCHEMA rp_destroy",
        "CREATE TABLE rp_destroy.parent (id bigint PRIMARY KEY)",
        "CREATE TABLE rp_destroy.t (id bigint PRIMARY KEY, name text)",
    ] {
        sqlx::raw_sql(AssertSqlSafe(s.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    exercise_destructive(
        &crate::db::Db::Postgres(pool),
        Driver::Postgres,
        "rp_destroy",
        "t",
        "parent",
    )
    .await;
}

#[tokio::test]
async fn live_mysql_destructive() {
    let Ok(host) = std::env::var("RECORDPRO_TEST_MYSQL_HOST") else {
        return;
    };
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_MYSQL_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "my-d".into(),
        "my-d".into(),
        String::new(),
    );
    c.driver = Driver::Mysql;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "3306").parse().unwrap();
    c.user = var("USER", "root");
    c.database = var("DB", "rp_test");
    let db_name = c.database.clone();
    let pool = crate::db::drivers::mysql::connect(
        &c,
        std::env::var("RECORDPRO_TEST_MYSQL_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
            .as_deref(),
        None,
    )
    .await
    .unwrap();
    for s in [
        "DROP TABLE IF EXISTS rp_dt",
        "DROP TABLE IF EXISTS rp_dparent",
        "CREATE TABLE rp_dparent (id BIGINT PRIMARY KEY) ENGINE=InnoDB",
        "CREATE TABLE rp_dt (id BIGINT PRIMARY KEY, name VARCHAR(40)) ENGINE=InnoDB",
    ] {
        sqlx::raw_sql(AssertSqlSafe(s.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    exercise_destructive(
        &crate::db::Db::MySql(pool),
        Driver::Mysql,
        &db_name,
        "rp_dt",
        "rp_dparent",
    )
    .await;
}

// ---- table actions ----

fn rename_to(to: &str) -> Vec<Change> {
    vec![Change::RenameTable { to: to.into() }]
}

#[test]
fn table_actions_per_driver() {
    assert_eq!(
        sql(Driver::Postgres, rename_to("clients")),
        ["ALTER TABLE public.customers RENAME TO clients"]
    );
    assert_eq!(
        sql(Driver::Mysql, rename_to("clients")),
        ["RENAME TABLE `public`.`customers` TO `public`.`clients`"]
    );
    assert_eq!(
        sql(Driver::Sqlite, rename_to("clients")),
        [r#"ALTER TABLE "customers" RENAME TO "clients""#]
    );
    assert_eq!(
        sql(Driver::Postgres, vec![Change::TruncateTable]),
        ["TRUNCATE TABLE public.customers"]
    );
    assert_eq!(
        sql(Driver::Sqlite, vec![Change::TruncateTable]),
        [r#"DELETE FROM "customers""#]
    );
    assert_eq!(
        sql(Driver::Mysql, vec![Change::DropTable]),
        ["DROP TABLE `public`.`customers`"]
    );
    assert_eq!(
        sql(Driver::Postgres, rename_to(r#"my "new" table"#)),
        [r#"ALTER TABLE public.customers RENAME TO "my ""new"" table""#]
    );
}

#[test]
fn table_actions_are_alone_and_destructive() {
    for c in [
        rename_to("clients"),
        vec![Change::TruncateTable],
        vec![Change::DropTable],
    ] {
        let planned = plan(
            Driver::Postgres,
            "public",
            "customers",
            &detail(),
            &c,
            &RefColumns::new(),
        )
        .unwrap();
        assert!(planned.iter().all(|p| p.destructive));
    }
    let two = vec![Change::DropTable, Change::AddColumn(col("x", "text"))];
    assert!(err(Driver::Postgres, two).contains("on their own"));
}

#[test]
fn views_can_only_be_dropped() {
    let mut view = detail();
    view.kind = TableKind::View;
    let run = |c: Change| {
        plan(
            Driver::Postgres,
            "public",
            "customers",
            &view,
            &[c],
            &RefColumns::new(),
        )
    };
    assert_eq!(
        run(Change::DropTable).unwrap()[0].sql,
        "DROP VIEW public.customers"
    );
    assert!(run(Change::TruncateTable).is_err());
    assert!(run(Change::RenameTable { to: "x".into() }).is_err());
}

#[test]
fn rename_target_is_checked() {
    let others = vec!["customers".to_string(), "Orders".to_string()];
    let check =
        |d, to: &str| check_rename_target(d, "customers", to, &others, d == Driver::Postgres);
    assert!(check(Driver::Sqlite, "orders").is_err());
    assert!(check(Driver::Mysql, "ORDERS").is_err());
    assert!(check(Driver::Postgres, "orders").is_ok());
    assert!(check(Driver::Postgres, "Orders").is_err());
    assert!(check(Driver::Postgres, "customers").is_err());
    assert!(check(Driver::Sqlite, "Customers").is_err());
    assert!(check(Driver::Postgres, "  ").is_err());
}

#[test]
fn table_actions_deserialize() {
    let c: Vec<Change> = serde_json::from_str(
        r#"[{"kind":"rename_table","to":"b"},{"kind":"truncate_table"},{"kind":"drop_table"}]"#,
    )
    .unwrap();
    assert_eq!(c.len(), 3);
}

#[tokio::test]
async fn sqlite_runs_each_table_action() {
    let (db, pool) = lite().await;
    let run = async |table: &str, change: Change| {
        let existing = db.table_detail("main", table).await.unwrap();
        let planned = plan(
            Driver::Sqlite,
            "main",
            table,
            &existing,
            &[change],
            &RefColumns::new(),
        )
        .unwrap();
        assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    };
    sqlx::query("INSERT INTO customers (name) VALUES ('a')")
        .execute(&pool)
        .await
        .unwrap();
    run(
        "customers",
        Change::RenameTable {
            to: "clients".into(),
        },
    )
    .await;
    run("clients", Change::TruncateTable).await;
    let (rows,): (i64,) = sqlx::query_as("SELECT count(*) FROM clients")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    run("clients", Change::DropTable).await;
    assert!(db.table_detail("main", "clients").await.is_err());
}

// ---- a locked table ----

fn server(
    prefix: &str,
    driver: Driver,
) -> Option<(crate::connection::config::ConnectionConfig, Option<String>)> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_{prefix}_{k}")).ok();
    let host = var("HOST")?;
    let mut c = crate::connection::config::ConnectionConfig::sqlite(
        "lock".into(),
        "lock".into(),
        String::new(),
    );
    c.driver = driver;
    c.file = None;
    c.host = host;
    c.port = var("PORT")?.parse().unwrap();
    c.user = var("USER")?;
    c.database = var("DB")?;
    Some((c, var("PASSWORD")))
}

fn drop_of(table: &str) -> Vec<Planned> {
    vec![Planned {
        sql: format!("DROP TABLE {table}"),
        label: "DROP TABLE".into(),
        change: 0,
        no_transaction: false,
        guard: None,
        destructive: true,
    }]
}

#[tokio::test]
async fn live_postgres_gives_up_on_a_locked_table() {
    let Some((c, password)) = server("PG", Driver::Postgres) else {
        return;
    };
    let pool = crate::db::drivers::postgres::connect(&c, password.as_deref(), None)
        .await
        .unwrap();
    for s in [
        "DROP TABLE IF EXISTS rp_locked",
        "CREATE TABLE rp_locked (id int)",
    ] {
        sqlx::raw_sql(s).execute(&pool).await.unwrap();
    }
    let mut holder = pool.acquire().await.unwrap();
    sqlx::raw_sql("BEGIN; SELECT * FROM rp_locked")
        .execute(&mut *holder)
        .await
        .unwrap();
    let db = crate::db::Db::Postgres(pool.clone());
    let plan = drop_of("rp_locked");
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        db.apply_planned(&plan, true),
    )
    .await
    .expect("the drop waited on the lock")
    .unwrap();
    assert!(
        report.statements[0]
            .error
            .as_deref()
            .unwrap()
            .contains("lock timeout")
    );
    assert!(report.rolled_back);
    sqlx::raw_sql("ROLLBACK")
        .execute(&mut *holder)
        .await
        .unwrap();
    sqlx::raw_sql("DROP TABLE rp_locked")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn live_mysql_gives_up_on_a_locked_table() {
    let Some((c, password)) = server("MYSQL", Driver::Mysql) else {
        return;
    };
    let pool = crate::db::drivers::mysql::connect(&c, password.as_deref(), None)
        .await
        .unwrap();
    for s in [
        "DROP TABLE IF EXISTS rp_locked",
        "CREATE TABLE rp_locked (id int)",
    ] {
        sqlx::raw_sql(s).execute(&pool).await.unwrap();
    }
    let mut holder = pool.acquire().await.unwrap();
    sqlx::raw_sql("BEGIN").execute(&mut *holder).await.unwrap();
    sqlx::raw_sql("SELECT * FROM rp_locked")
        .execute(&mut *holder)
        .await
        .unwrap();
    let db = crate::db::Db::MySql(pool.clone());
    let plan = drop_of("rp_locked");
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        db.apply_planned(&plan, true),
    )
    .await
    .expect("the drop waited on the lock")
    .unwrap();
    assert!(
        report.statements[0]
            .error
            .as_deref()
            .unwrap()
            .contains("Lock wait timeout")
    );
    sqlx::raw_sql("ROLLBACK")
        .execute(&mut *holder)
        .await
        .unwrap();
    drop(holder);
    // The short wait must not stay on the pooled connection.
    for _ in 0..4 {
        let (wait,): (u64,) = sqlx::query_as("SELECT @@session.lock_wait_timeout")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(wait > 1000, "lock_wait_timeout left at {wait}");
    }
    sqlx::raw_sql("DROP TABLE rp_locked")
        .execute(&pool)
        .await
        .unwrap();
}

#[test]
fn mysql_case_follows_the_server() {
    let others = vec!["customers".to_string(), "Orders".to_string()];
    let check = |to: &str| check_rename_target(Driver::Mysql, "customers", to, &others, true);
    assert!(check("Customers").is_ok());
    assert!(check("orders").is_ok());
    assert!(check("Orders").is_err());
}

#[test]
fn postgres_refuses_names_it_would_cut() {
    let check = |d, to: String| check_rename_target(d, "customers", &to, &[], true);
    assert!(check(Driver::Postgres, "a".repeat(63)).is_ok());
    assert!(check(Driver::Postgres, "a".repeat(64)).is_err());
    // Counted in bytes, as PostgreSQL does.
    assert!(check(Driver::Postgres, "é".repeat(32)).is_err());
    assert!(check(Driver::Mysql, "é".repeat(32)).is_ok());
}

#[tokio::test]
async fn live_postgres_drops_materialized_views_and_foreign_tables() {
    let Some((c, password)) = server("PG", Driver::Postgres) else {
        return;
    };
    let pool = crate::db::drivers::postgres::connect(&c, password.as_deref(), None)
        .await
        .unwrap();
    for s in [
        "DROP MATERIALIZED VIEW IF EXISTS rp_mat",
        "CREATE MATERIALIZED VIEW rp_mat AS SELECT 1 AS id",
        "CREATE EXTENSION IF NOT EXISTS postgres_fdw",
        "DROP SERVER IF EXISTS rp_far CASCADE",
        "CREATE SERVER rp_far FOREIGN DATA WRAPPER postgres_fdw",
        "CREATE FOREIGN TABLE rp_foreign (id int) SERVER rp_far",
    ] {
        sqlx::raw_sql(s).execute(&pool).await.unwrap();
    }
    let db = crate::db::Db::Postgres(pool.clone());
    for (table, expected) in [
        ("rp_mat", "DROP MATERIALIZED VIEW public.rp_mat"),
        ("rp_foreign", "DROP FOREIGN TABLE public.rp_foreign"),
    ] {
        let existing = db.table_detail("public", table).await.unwrap();
        let planned = plan(
            Driver::Postgres,
            "public",
            table,
            &existing,
            &[Change::DropTable],
            &RefColumns::new(),
        )
        .unwrap();
        assert_eq!(planned[0].sql, expected);
        assert!(db.apply_planned(&planned, true).await.unwrap().committed);
    }
    sqlx::raw_sql("DROP SERVER rp_far")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn live_postgres_gives_up_on_a_locked_table_outside_a_transaction() {
    let Some((c, password)) = server("PG", Driver::Postgres) else {
        return;
    };
    let pool = crate::db::drivers::postgres::connect(&c, password.as_deref(), None)
        .await
        .unwrap();
    for s in [
        "DROP TABLE IF EXISTS rp_locked2",
        "CREATE TABLE rp_locked2 (id int)",
    ] {
        sqlx::raw_sql(s).execute(&pool).await.unwrap();
    }
    let mut holder = pool.acquire().await.unwrap();
    sqlx::raw_sql("BEGIN; SELECT * FROM rp_locked2")
        .execute(&mut *holder)
        .await
        .unwrap();
    let db = crate::db::Db::Postgres(pool.clone());
    let plan = drop_of("rp_locked2");
    let report = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        db.apply_planned(&plan, false),
    )
    .await
    .expect("the drop waited on the lock")
    .unwrap();
    assert!(
        report.statements[0]
            .error
            .as_deref()
            .unwrap()
            .contains("lock timeout")
    );
    sqlx::raw_sql("ROLLBACK")
        .execute(&mut *holder)
        .await
        .unwrap();
    drop(holder);
    // The limit must not stay on the pooled connection.
    for _ in 0..4 {
        let (wait,): (String,) = sqlx::query_as("SELECT current_setting('lock_timeout')")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(wait, "0");
    }
    sqlx::raw_sql("DROP TABLE rp_locked2")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn live_mysql_says_how_it_compares_names() {
    let Some((c, password)) = server("MYSQL", Driver::Mysql) else {
        return;
    };
    let pool = crate::db::drivers::mysql::connect(&c, password.as_deref(), None)
        .await
        .unwrap();
    let (setting,): (i64,) = sqlx::query_as("SELECT CAST(@@lower_case_table_names AS SIGNED)")
        .fetch_one(&pool)
        .await
        .unwrap();
    let db = crate::db::Db::MySql(pool);
    assert_eq!(db.exact_table_names().await.unwrap(), setting == 0);
}
