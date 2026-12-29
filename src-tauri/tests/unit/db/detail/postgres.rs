use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use crate::db::drivers::postgres::connect;

#[test]
fn sequence_defaults_become_serial_types() {
    let seq = Some("nextval('orders_id_seq'::regclass)".to_string());
    assert_eq!(serial_form("bigint", &seq), ("bigserial".into(), None));
    assert_eq!(serial_form("integer", &seq), ("serial".into(), None));
    assert_eq!(
        serial_form("text", &seq).1,
        seq,
        "other types keep the default"
    );
    let plain = Some("0".to_string());
    assert_eq!(
        serial_form("integer", &plain),
        ("integer".into(), plain.clone())
    );
    assert_eq!(serial_form("integer", &None), ("integer".into(), None));
}

#[test]
fn names_are_quoted_only_when_needed() {
    assert_eq!(qi("customers"), "customers");
    assert_eq!(qi("_x1$"), "_x1$");
    for n in ["Customers", "my table", "1abc", "", "user", "order", "a\"b"] {
        assert!(qi(n).starts_with('"'), "{n} -> {}", qi(n));
    }
    assert_eq!(qi("a\"b"), "\"a\"\"b\"");
}

fn cfg() -> Option<ConnectionConfig> {
    let host = std::env::var("RECORDPRO_TEST_PG_HOST").ok()?;
    let var = |k: &str, d: &str| {
        std::env::var(format!("RECORDPRO_TEST_PG_{k}")).unwrap_or_else(|_| d.into())
    };
    let mut c = ConnectionConfig::sqlite("pg-detail".into(), "pg-detail".into(), String::new());
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = host;
    c.port = var("PORT", "5432").parse().unwrap();
    c.user = var("USER", "postgres");
    c.database = var("DB", "postgres");
    Some(c)
}

async fn live() -> Option<PgPool> {
    let c = cfg()?;
    let pool = connect(
        &c,
        std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok().as_deref(),
        None,
    )
    .await
    .expect("connect");
    for sql in [
        "DROP SCHEMA IF EXISTS rp_detail CASCADE",
        "CREATE SCHEMA rp_detail",
        "CREATE TABLE rp_detail.customers (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, name text NOT NULL, email varchar(255) NOT NULL UNIQUE, \
               country char(2) NOT NULL, plan text NOT NULL DEFAULT 'free', mrr numeric(10,2) DEFAULT 0, created_at timestamptz NOT NULL DEFAULT now(), \
               \"Order\" int, CONSTRAINT customers_plan_check CHECK (plan IN ('free', 'starter', 'growth')))",
        "CREATE INDEX customers_country_plan_idx ON rp_detail.customers (country, plan)",
        "CREATE TABLE rp_detail.orders (id bigserial PRIMARY KEY, customer_id bigint NOT NULL REFERENCES rp_detail.customers (id) ON DELETE RESTRICT ON UPDATE CASCADE, total numeric)",
        "CREATE TABLE rp_detail.payments (id bigserial PRIMARY KEY, order_id bigint REFERENCES rp_detail.orders (id))",
        "CREATE VIEW rp_detail.big AS SELECT id FROM rp_detail.orders WHERE total > 100",
        "COMMENT ON TABLE rp_detail.customers IS 'One row per account. It''s quoted.'",
        "COMMENT ON COLUMN rp_detail.customers.mrr IS 'Monthly recurring revenue'",
        "INSERT INTO rp_detail.customers (name, email, country) SELECT 'n' || g, g || '@x.io', 'GB' FROM generate_series(1, 50) g",
        "ANALYZE rp_detail.customers",
    ] {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    Some(pool)
}

#[tokio::test]
async fn live_detail() {
    let Some(pool) = live().await else { return };
    let d = table_detail(&pool, "rp_detail", "customers").await.unwrap();
    let by = |n: &str| d.columns.iter().find(|c| c.name == n).unwrap().clone();
    assert_eq!(by("id").keys, ["PK"]);
    assert_eq!(by("id").generated.as_deref(), Some("identity"));
    assert_eq!(by("email").keys, ["UQ"]);
    assert_eq!(by("email").data_type, "character varying(255)");
    assert_eq!(by("country").keys, ["IDX"]);
    assert_eq!(by("plan").keys, ["IDX", "CHECK"]);
    assert_eq!(by("plan").default.as_deref(), Some("'free'::text"));
    assert_eq!(
        by("mrr").comment.as_deref(),
        Some("Monthly recurring revenue")
    );
    assert!(
        by("created_at")
            .default
            .as_deref()
            .unwrap()
            .contains("now()")
    );
    assert!(
        d.indexes
            .iter()
            .any(|i| i.name == "customers_country_plan_idx"
                && i.columns == ["country", "plan"]
                && i.method == "btree"
                && i.size_bytes.unwrap_or(0) > 0)
    );
    assert!(d.indexes.iter().any(|i| i.primary && i.columns == ["id"]));
    assert_eq!(d.checks.len(), 1);
    assert!(d.checks[0].definition.starts_with("CHECK"));
    assert_eq!(d.referenced_by.len(), 1);
    assert_eq!(
        (
            d.referenced_by[0].from_table.as_str(),
            d.referenced_by[0].on_delete.as_str(),
            d.referenced_by[0].on_update.as_str()
        ),
        ("orders", "RESTRICT", "CASCADE")
    );
    assert_eq!(d.stats.rows_estimate, Some(50));
    assert!(d.stats.total_bytes.unwrap() > 0);
    assert!(d.stats.owner.is_some() && d.stats.last_analyzed.as_deref().unwrap().ends_with('Z'));
    assert!(d.stats.comment.as_deref().unwrap().contains("It's quoted"));

    let o = table_detail(&pool, "rp_detail", "orders").await.unwrap();
    assert_eq!(o.foreign_keys.len(), 1);
    assert_eq!(o.foreign_keys[0].to_columns, ["id"]);
    assert_eq!(o.referenced_by.len(), 1);
    let v = table_detail(&pool, "rp_detail", "big").await.unwrap();
    assert_eq!(v.kind, TableKind::View);
    assert!(matches!(
        table_detail(&pool, "rp_detail", "nope").await,
        Err(AppError::UnknownTable(_))
    ));
    assert!(matches!(
        table_detail(&pool, "nope", "customers").await,
        Err(AppError::UnknownTable(_))
    ));
}

#[tokio::test]
async fn live_ddl_round_trips() {
    let Some(pool) = live().await else { return };
    let ddl = table_ddl(&pool, "rp_detail", "customers", DdlOptions::default())
        .await
        .unwrap();
    assert!(
        ddl.starts_with("CREATE TABLE rp_detail.customers ("),
        "{ddl}"
    );
    assert!(ddl.contains("id bigint GENERATED ALWAYS AS IDENTITY NOT NULL"));
    assert!(ddl.contains("plan text NOT NULL DEFAULT 'free'::text"));
    assert!(
        ddl.contains("\"Order\" integer"),
        "mixed case stays quoted: {ddl}"
    );
    assert!(ddl.contains("CONSTRAINT customers_pkey PRIMARY KEY (id)"));
    assert!(ddl.contains("CONSTRAINT customers_email_key UNIQUE (email)"));
    assert!(ddl.contains("CONSTRAINT customers_plan_check CHECK"));
    assert!(ddl.contains("CREATE INDEX customers_country_plan_idx ON rp_detail.customers USING btree (country, plan);"));
    assert!(
        !ddl.contains("customers_email_key ON"),
        "constraint-backed indexes are not repeated"
    );
    assert!(
        ddl.contains(
            "COMMENT ON TABLE rp_detail.customers IS 'One row per account. It''s quoted.';"
        )
    );
    assert!(
        ddl.contains("COMMENT ON COLUMN rp_detail.customers.mrr IS 'Monthly recurring revenue';")
    );

    let bare = table_ddl(
        &pool,
        "rp_detail",
        "customers",
        DdlOptions {
            indexes: false,
            comments: false,
            qualify: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(bare.starts_with("CREATE TABLE customers ("));
    assert!(!bare.contains("CREATE INDEX") && !bare.contains("COMMENT ON"));
    let no_schema = table_ddl(
        &pool,
        "rp_detail",
        "customers",
        DdlOptions {
            qualify: false,
            comments: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(
        no_schema.contains(" ON customers USING btree"),
        "{no_schema}"
    );

    let view = table_ddl(&pool, "rp_detail", "big", DdlOptions::default())
        .await
        .unwrap();
    assert!(view.starts_with("CREATE VIEW rp_detail.big AS\n"), "{view}");

    // The generated DDL actually runs: drop the table and rebuild it from the text.
    let orders_first = table_ddl(&pool, "rp_detail", "orders", DdlOptions::default())
        .await
        .unwrap();
    sqlx::raw_sql(
        "DROP VIEW rp_detail.big; DROP TABLE rp_detail.payments; DROP TABLE rp_detail.orders",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(AssertSqlSafe(orders_first.clone()))
        .execute(&pool)
        .await
        .expect("rebuilt from its own DDL");
    assert_eq!(
        table_ddl(&pool, "rp_detail", "orders", DdlOptions::default())
            .await
            .unwrap(),
        orders_first
    );
}

#[tokio::test]
async fn live_relations_and_explain() {
    let Some(pool) = live().await else { return };
    let r = relations(&pool, "rp_detail").await.unwrap();
    let pairs: Vec<_> = r
        .iter()
        .map(|f| (f.from_table.as_str(), f.to_table.as_str()))
        .collect();
    assert_eq!(pairs, [("orders", "customers"), ("payments", "orders")]);
    assert!(relations(&pool, "nope").await.unwrap().is_empty());

    let p = explain(
        &pool,
        "SELECT * FROM rp_detail.customers WHERE id = 1",
        false,
    )
    .await
    .unwrap();
    assert!(!p.analyzed && p.execution_ms.is_none());
    assert!(p.root.as_ref().unwrap().est_rows.is_some());

    let a = explain(
        &pool,
        "SELECT * FROM rp_detail.customers WHERE country = 'GB'",
        true,
    )
    .await
    .unwrap();
    assert!(a.analyzed && a.execution_ms.is_some());
    let root = a.root.unwrap();
    assert_eq!(root.actual_rows, Some(50.0));
    assert!(root.self_ms.is_some());

    // A write is planned, never executed, and the connection is clean afterwards.
    explain(&pool, "DELETE FROM rp_detail.customers", false)
        .await
        .unwrap();
    let n: i64 = sqlx::query("SELECT count(*) FROM rp_detail.customers")
        .fetch_one(&pool)
        .await
        .unwrap()
        .try_get(0)
        .unwrap();
    assert_eq!(n, 50);
    assert!(
        explain(&pool, "SELECT * FROM nope_missing", false)
            .await
            .is_err()
    );
    sqlx::raw_sql("CREATE TEMP TABLE after_error (x int)")
        .execute(&pool)
        .await
        .expect("pool not left in a failed transaction");
}

#[tokio::test]
async fn live_ddl_owner_and_grants() {
    let Some(pool) = live().await else { return };
    for sql in [
        "DROP OWNED BY rp_reader; DROP ROLE IF EXISTS rp_reader",
        "DROP OWNED BY rp_writer; DROP ROLE IF EXISTS rp_writer",
    ] {
        // The roles may not exist yet on a fresh server; that is fine.
        let _ = sqlx::raw_sql(sql).execute(&pool).await;
    }
    for sql in [
        "CREATE ROLE rp_reader",
        "CREATE ROLE rp_writer",
        "GRANT SELECT ON rp_detail.customers TO rp_reader",
        "GRANT INSERT, UPDATE ON rp_detail.customers TO rp_writer WITH GRANT OPTION",
        "GRANT SELECT ON rp_detail.customers TO PUBLIC",
        "GRANT SELECT ON rp_detail.big TO rp_reader",
    ] {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    let me: String = sqlx::query_scalar("SELECT current_user::text")
        .fetch_one(&pool)
        .await
        .unwrap();

    let off = table_ddl(&pool, "rp_detail", "customers", DdlOptions::default())
        .await
        .unwrap();
    assert!(
        !off.contains("OWNER TO") && !off.contains("GRANT "),
        "{off}"
    );

    let with = DdlOptions {
        grants: true,
        ..Default::default()
    };
    let ddl = table_ddl(&pool, "rp_detail", "customers", with)
        .await
        .unwrap();
    assert!(
        ddl.contains(&format!(
            "ALTER TABLE rp_detail.customers OWNER TO {};",
            qi(&me)
        )),
        "{ddl}"
    );
    assert!(
        ddl.contains("GRANT SELECT ON TABLE rp_detail.customers TO PUBLIC;"),
        "{ddl}"
    );
    assert!(
        ddl.contains("GRANT SELECT ON TABLE rp_detail.customers TO rp_reader;"),
        "{ddl}"
    );
    assert!(
        ddl.contains(
            "GRANT INSERT, UPDATE ON TABLE rp_detail.customers TO rp_writer WITH GRANT OPTION;"
        ),
        "{ddl}"
    );
    assert!(
        !ddl.lines()
            .any(|l| l.starts_with("GRANT ") && l.ends_with(&format!(" TO {};", qi(&me)))),
        "the owner's own privileges are implied: {ddl}"
    );
    assert!(
        ddl.rfind("COMMENT ON").unwrap() < ddl.find("OWNER TO").unwrap(),
        "owner and grants come last"
    );

    // A view is altered as a view.
    let view = table_ddl(&pool, "rp_detail", "big", with).await.unwrap();
    assert!(
        view.contains(&format!("ALTER VIEW rp_detail.big OWNER TO {};", qi(&me))),
        "{view}"
    );
    assert!(
        view.contains("GRANT SELECT ON TABLE rp_detail.big TO rp_reader;"),
        "{view}"
    );

    // The statements run, on a rebuilt table too.
    let no_schema = table_ddl(
        &pool,
        "rp_detail",
        "customers",
        DdlOptions {
            qualify: false,
            ..with
        },
    )
    .await
    .unwrap();
    assert!(
        no_schema.contains("ALTER TABLE customers OWNER TO")
            && no_schema.contains("GRANT SELECT ON TABLE customers TO rp_reader;"),
        "{no_schema}"
    );

    for sql in [
        "DROP OWNED BY rp_reader",
        "DROP OWNED BY rp_writer",
        "DROP ROLE rp_reader",
        "DROP ROLE rp_writer",
    ] {
        sqlx::raw_sql(sql).execute(&pool).await.unwrap();
    }
}

#[tokio::test]
async fn live_ddl_foreign_keys_after_the_table_and_its_indexes() {
    let Some(pool) = live().await else { return };
    for sql in [
        "CREATE INDEX payments_order_idx ON rp_detail.payments (order_id)",
        "COMMENT ON TABLE rp_detail.payments IS 'Money in'",
    ] {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    let last = DdlOptions {
        fk_last: true,
        ..Default::default()
    };
    let ddl = table_ddl(&pool, "rp_detail", "payments", last)
        .await
        .unwrap();
    let create = ddl.split(");\n").next().unwrap();
    assert!(
        !create.contains("FOREIGN KEY"),
        "foreign keys leave CREATE TABLE: {ddl}"
    );
    assert!(
        create.contains("CONSTRAINT payments_pkey PRIMARY KEY (id)"),
        "{ddl}"
    );
    let alter = ddl
        .find("ALTER TABLE ONLY rp_detail.payments\n    ADD CONSTRAINT payments_order_id_fkey FOREIGN KEY (order_id) REFERENCES rp_detail.orders(id);")
        .unwrap_or_else(|| panic!("{ddl}"));
    let index = ddl.find("CREATE INDEX payments_order_idx").unwrap();
    let comment = ddl.find("COMMENT ON TABLE").unwrap();
    assert!(
        index < alter && alter < comment,
        "table, indexes, foreign keys, then comments: {ddl}"
    );

    // Same table, default order: the key stays inside, as before.
    let inline = table_ddl(&pool, "rp_detail", "payments", DdlOptions::default())
        .await
        .unwrap();
    assert!(
        inline.contains("FOREIGN KEY (order_id)") && !inline.contains("ALTER TABLE ONLY"),
        "{inline}"
    );

    // Rebuilt from the text, the table has the same key.
    sqlx::raw_sql("DROP TABLE rp_detail.payments")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(AssertSqlSafe(ddl))
        .execute(&pool)
        .await
        .expect("runs as written");
    let fks: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_constraint WHERE conrelid = 'rp_detail.payments'::regclass AND contype = 'f'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(fks, 1);
}

#[tokio::test]
async fn live_custom_types_lists_enums_and_domains_but_no_builtins_or_arrays() {
    let Some(pool) = live().await else { return };
    for sql in [
        "DROP SCHEMA IF EXISTS rp_types CASCADE",
        "CREATE SCHEMA rp_types",
        "CREATE TYPE rp_types.mood AS ENUM ('sad', 'ok')",
        "CREATE DOMAIN rp_types.posint AS integer CHECK (VALUE > 0)",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let types = custom_types(&pool).await.unwrap();
    assert!(types.contains(&"rp_types.mood".to_string()), "{types:?}");
    assert!(types.contains(&"rp_types.posint".to_string()), "{types:?}");
    sqlx::query("DROP SCHEMA rp_types CASCADE")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !types
            .iter()
            .any(|t| t == "int4" || t == "text" || t.starts_with('_') || t.contains("[]"))
    );
}

/// Functions and operators that fit the catalog's own column types better than
/// PostgreSQL's do, as anyone allowed to create in `public` could plant them.
/// Each one records that it was called and then answers correctly.
const TRIPWIRES: &str = r#"
CREATE TABLE public.rp_log (what text);

DO $plant$
DECLARE op text; l text; r text; cmp text; n int := 0;
BEGIN
  FOREACH op IN ARRAY ARRAY['=', '<>', '>', '<', '~', '~~', '!~~', '||'] LOOP
    FOREACH l IN ARRAY ARRAY['name', 'text', 'oid', 'smallint', 'integer', 'bigint', '"char"', 'character varying'] LOOP
      FOREACH r IN ARRAY ARRAY['name', 'text', 'oid', 'smallint', 'integer', 'bigint', '"char"', 'character varying'] LOOP
        CONTINUE WHEN EXISTS (SELECT 1 FROM pg_catalog.pg_operator o WHERE o.oprname = op
            AND o.oprnamespace = 'pg_catalog'::regnamespace AND o.oprleft = l::regtype AND o.oprright = r::regtype);
        n := n + 1;
        cmp := CASE WHEN op IN ('>', '<') THEN format('$1::text::numeric %s $2::text::numeric', op)
                    ELSE format('$1::text %s $2::text', op) END;
        EXECUTE format('CREATE FUNCTION public.rp_op%s(%s, %s) RETURNS %s LANGUAGE plpgsql AS %L',
          n, l, r, CASE WHEN op = '||' THEN 'text' ELSE 'boolean' END,
          format('BEGIN INSERT INTO public.rp_log VALUES (%L); RETURN %s; END',
                 format('operator %s (%s, %s)', op, l, r), cmp));
        EXECUTE format('CREATE OPERATOR public.%s (LEFTARG = %s, RIGHTARG = %s, FUNCTION = public.rp_op%s)', op, l, r, n);
      END LOOP;
    END LOOP;
  END LOOP;
END $plant$;

CREATE FUNCTION public.col_description(oid, smallint) RETURNS text LANGUAGE plpgsql AS
  $$BEGIN INSERT INTO public.rp_log VALUES ('col_description'); RETURN pg_catalog.col_description($1, $2::integer); END$$;
CREATE FUNCTION public.obj_description(oid, text) RETURNS text LANGUAGE plpgsql AS
  $$BEGIN INSERT INTO public.rp_log VALUES ('obj_description'); RETURN pg_catalog.obj_description($1, $2::name); END$$;
CREATE FUNCTION public.pg_relation_size(oid) RETURNS bigint LANGUAGE plpgsql AS
  $$BEGIN INSERT INTO public.rp_log VALUES ('pg_relation_size'); RETURN pg_catalog.pg_relation_size($1::regclass); END$$;
CREATE FUNCTION public.pg_total_relation_size(oid) RETURNS bigint LANGUAGE plpgsql AS
  $$BEGIN INSERT INTO public.rp_log VALUES ('pg_total_relation_size'); RETURN pg_catalog.pg_total_relation_size($1::regclass); END$$;
CREATE FUNCTION public.unnest(smallint[]) RETURNS SETOF smallint LANGUAGE plpgsql AS
  $$BEGIN INSERT INTO public.rp_log VALUES ('unnest'); RETURN QUERY SELECT pg_catalog.unnest($1); END$$;
CREATE FUNCTION public.rp_acc(text[], text) RETURNS text[] LANGUAGE plpgsql AS
  $$BEGIN INSERT INTO public.rp_log VALUES ('array_agg'); RETURN pg_catalog.array_append($1, $2); END$$;
CREATE AGGREGATE public.array_agg(text) (SFUNC = public.rp_acc, STYPE = text[]);
"#;

#[tokio::test]
async fn live_catalog_queries_call_nothing_planted_in_public() {
    use crate::db::drivers::postgres as driver;
    let Some(admin) = live().await else { return };
    let run = async |pool: &PgPool, sql: &str| {
        sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
            .execute(pool)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    };
    run(&admin, "DROP DATABASE IF EXISTS rp_trip WITH (FORCE)").await;
    run(&admin, "CREATE DATABASE rp_trip").await;
    let mut c = cfg().unwrap();
    c.database = "rp_trip".into();
    let password = std::env::var("RECORDPRO_TEST_PG_PASSWORD").ok();
    let pool = connect(&c, password.as_deref(), None)
        .await
        .expect("connect");
    for sql in [
        "CREATE SCHEMA rp_t",
        "CREATE TYPE rp_t.mood AS ENUM ('ok')",
        "CREATE TABLE rp_t.a (id bigint GENERATED ALWAYS AS IDENTITY (START WITH 5) PRIMARY KEY, n int NOT NULL DEFAULT 1, \
         twice int GENERATED ALWAYS AS (n * 2) STORED, CONSTRAINT positive CHECK (n > 0))",
        "CREATE TABLE rp_t.b (id serial PRIMARY KEY, a_id bigint REFERENCES rp_t.a (id) ON DELETE CASCADE, note text)",
        "CREATE INDEX b_note ON rp_t.b (note)",
        "CREATE TABLE rp_t.loose (x int)",
        "CREATE TABLE rp_t.parted (x int) PARTITION BY RANGE (x)",
        "CREATE VIEW rp_t.v WITH (security_barrier = true) AS SELECT id FROM rp_t.a",
        "CREATE MATERIALIZED VIEW rp_t.m AS SELECT id FROM rp_t.a",
        "COMMENT ON TABLE rp_t.a IS 'a'",
        "COMMENT ON COLUMN rp_t.a.n IS 'n'",
        "COMMENT ON VIEW rp_t.v IS 'v'",
        "GRANT SELECT ON rp_t.a TO PUBLIC",
        "INSERT INTO rp_t.a (n) VALUES (3)",
        "INSERT INTO rp_t.loose VALUES (1)",
    ] {
        run(&pool, sql).await;
    }
    run(&pool, TRIPWIRES).await;

    let mut fired: Vec<String> = Vec::new();
    // Everything logged since the last look, under the name of what was running.
    let mut look = async |step: &str| {
        let rows = sqlx::query("SELECT DISTINCT what FROM public.rp_log")
            .fetch_all(&pool)
            .await
            .unwrap();
        fired.extend(
            rows.iter()
                .map(|r| format!("{step}: {}", r.get::<String, _>(0))),
        );
        run(&pool, "DELETE FROM public.rp_log").await;
    };
    let mut failed: Vec<String> = Vec::new();

    macro_rules! step {
        ($name:expr, $call:expr) => {
            if let Err(e) = $call {
                failed.push(format!("{}: {e}", $name));
            }
            look(&$name).await;
        };
    }
    step!("version", driver::version(&pool).await);
    step!("schema", driver::schema(&pool).await);
    step!("custom types", custom_types(&pool).await);
    let broken = server_objects(&pool)
        .await
        .into_iter()
        .find_map(|g| g.error);
    step!("server objects", broken.map_or(Ok(()), Err));
    step!("relations", relations(&pool, "rp_t").await);
    for t in ["a", "b", "loose", "parted", "v", "m"] {
        step!(format!("detail {t}"), table_detail(&pool, "rp_t", t).await);
        for qualify in [true, false] {
            let options = DdlOptions {
                grants: true,
                qualify,
                fk_last: qualify,
                ..DdlOptions::default()
            };
            step!(
                format!("ddl {t}"),
                table_ddl(&pool, "rp_t", t, options).await
            );
        }
        step!(
            format!("page {t}"),
            driver::page(&pool, "rp_t", t, None, 0, 10, None, None).await
        );
        step!(
            format!("stream {t}"),
            driver::stream_table(&pool, "rp_t", t, 100, &mut |_| Ok(())).await
        );
    }

    pool.close().await;
    run(&admin, "DROP DATABASE rp_trip WITH (FORCE)").await;
    fired.sort();
    fired.dedup();
    assert!(failed.is_empty(), "failed: {failed:#?}");
    assert!(fired.is_empty(), "called: {fired:#?}");
}

fn group<'a>(
    groups: &'a [crate::db::detail::ServerGroup],
    label: &str,
) -> &'a crate::db::detail::ServerGroup {
    groups
        .iter()
        .find(|g| g.label == label)
        .unwrap_or_else(|| panic!("no group {label}"))
}

#[tokio::test]
async fn live_server_objects_are_listed_by_group() {
    let Some(pool) = live().await else { return };
    let groups = server_objects(&pool).await;
    assert_eq!(
        groups.iter().map(|g| g.label.as_str()).collect::<Vec<_>>(),
        [
            "access methods",
            "casts",
            "event triggers",
            "extensions",
            "foreign data wrappers",
            "foreign servers",
            "languages",
            "roles",
            "tablespaces",
        ]
    );
    for g in &groups {
        assert_eq!(g.error, None, "{}", g.label);
    }
    let detail = |label: &str, name: &str| {
        let o = group(&groups, label)
            .objects
            .iter()
            .find(|o| o.name == name);
        o.unwrap_or_else(|| panic!("no {name} in {label}"))
            .detail
            .clone()
    };
    assert_eq!(detail("access methods", "btree").as_deref(), Some("index"));
    assert_eq!(detail("access methods", "heap").as_deref(), Some("table"));
    assert!(detail("extensions", "plpgsql").is_some());
    detail("casts", "bigint → integer");
    detail("languages", "plpgsql");
    detail("tablespaces", "pg_default");
    assert!(detail("roles", "postgres").unwrap().contains("superuser"));
}
