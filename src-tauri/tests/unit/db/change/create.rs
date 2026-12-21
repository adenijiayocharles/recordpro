use super::*;

fn col(name: &str, ty: &str) -> NewColumn {
    NewColumn {
        name: name.into(),
        data_type: ty.into(),
        default: None,
        not_null: false,
        primary_key: false,
        unique: false,
        auto_increment: false,
        comment: None,
    }
}

fn table(columns: Vec<NewColumn>) -> NewTable {
    NewTable {
        name: "orders".into(),
        columns,
        comment: None,
    }
}

fn pk(name: &str, ty: &str) -> NewColumn {
    NewColumn {
        primary_key: true,
        ..col(name, ty)
    }
}

#[test]
fn postgres_writes_keys_defaults_and_comments() {
    let mut note = col("note", "text");
    note.comment = Some("it's free text".into());
    let mut total = col("total", "numeric(10,2)");
    total.not_null = true;
    total.default = Some("0".into());
    let mut t = table(vec![pk("id", "bigserial"), total, note]);
    t.comment = Some("Customer orders".into());
    let p = plan_create_table(Driver::Postgres, "public", &t, &[]).unwrap();
    assert_eq!(
        p[0].sql,
        "CREATE TABLE public.orders (\n  id bigserial NOT NULL,\n  total numeric(10,2) DEFAULT 0 NOT NULL,\n  note text,\n  PRIMARY KEY (id)\n)"
    );
    assert_eq!(
        p[1].sql,
        "COMMENT ON TABLE public.orders IS 'Customer orders'"
    );
    assert_eq!(
        p[2].sql,
        "COMMENT ON COLUMN public.orders.note IS 'it''s free text'"
    );
}

#[test]
fn several_primary_key_columns_make_one_composite_key() {
    let t = table(vec![pk("a", "int"), pk("b", "int")]);
    let p = plan_create_table(Driver::Sqlite, "main", &t, &[]).unwrap();
    assert!(p[0].sql.ends_with("PRIMARY KEY (\"a\", \"b\")\n)"));
    assert_eq!(p.len(), 1);
}

#[test]
fn mysql_auto_increment_and_comments_are_inline() {
    let mut id = pk("id", "int unsigned");
    id.auto_increment = true;
    let mut name = col("name", "varchar(80)");
    name.unique = true;
    name.comment = Some("who".into());
    let mut t = table(vec![id, name]);
    t.comment = Some("Orders".into());
    let p = plan_create_table(Driver::Mysql, "shop", &t, &[]).unwrap();
    assert_eq!(
        p[0].sql,
        "CREATE TABLE `shop`.`orders` (\n  `id` int unsigned NOT NULL AUTO_INCREMENT,\n  `name` varchar(80) UNIQUE COMMENT 'who',\n  PRIMARY KEY (`id`)\n) COMMENT = 'Orders'"
    );
    assert_eq!(p.len(), 1);
}

#[test]
fn refuses_what_the_dialect_cannot_do() {
    let mut auto = pk("id", "int");
    auto.auto_increment = true;
    assert!(
        plan_create_table(Driver::Postgres, "public", &table(vec![auto.clone()]), &[]).is_err()
    );
    auto.primary_key = false;
    assert!(plan_create_table(Driver::Mysql, "s", &table(vec![auto]), &[]).is_err());
    let mut c = col("a", "text");
    c.comment = Some("x".into());
    assert!(plan_create_table(Driver::Sqlite, "main", &table(vec![c]), &[]).is_err());
}

#[test]
fn refuses_bad_tables() {
    let ok = vec![col("a", "int")];
    assert!(plan_create_table(Driver::Postgres, "public", &table(vec![]), &[]).is_err());
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(vec![col("a", "int"), col("a", "text")]),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_table(
            Driver::Mysql,
            "s",
            &table(vec![col("A", "int"), col("a", "int")]),
            &[]
        )
        .is_err()
    );
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(vec![col("A", "int"), col("a", "int")]),
            &[]
        )
        .is_ok()
    );
    assert!(
        plan_create_table(
            Driver::Sqlite,
            "main",
            &table(ok.clone()),
            &["ORDERS".into()]
        )
        .is_err()
    );
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(ok.clone()),
            &["ORDERS".into()]
        )
        .is_ok()
    );
    assert!(
        plan_create_table(
            Driver::Postgres,
            "public",
            &table(vec![col("a", "int); DROP TABLE x; --")]),
            &[]
        )
        .is_err()
    );
    let mut d = col("a", "int");
    d.default = Some("1); DROP TABLE x".into());
    assert!(plan_create_table(Driver::Postgres, "public", &table(vec![d]), &[]).is_err());
    assert!(plan_create_table(Driver::Mongodb, "x", &table(ok), &[]).is_err());
}

#[test]
fn names_are_quoted_so_they_cannot_break_out() {
    let mut t = table(vec![col("we\"ird", "int")]);
    t.name = "t\"; DROP TABLE x; --".into();
    let p = plan_create_table(Driver::Postgres, "public", &t, &[]).unwrap();
    assert!(p[0].sql.contains("\"t\"\"; DROP TABLE x; --\""));
    assert!(p[0].sql.contains("\"we\"\"ird\""));
}

#[tokio::test]
async fn sqlite_runs_what_it_plans() {
    let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
    let mut name = col("name", "text");
    name.unique = true;
    name.default = Some("'x'".into());
    let t = table(vec![pk("a", "integer"), pk("b", "integer"), name]);
    let p = plan_create_table(Driver::Sqlite, "main", &t, &[]).unwrap();
    let report = crate::db::Db::Sqlite(pool.clone())
        .apply_planned(&p, true)
        .await
        .unwrap();
    assert!(report.committed, "{report:?}");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_table_info('orders')")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 3);
}
