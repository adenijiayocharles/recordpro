use std::collections::BTreeSet;

use sqlx::postgres::PgPool;
use sqlx::{AssertSqlSafe, Row};

use super::*;
use crate::connection::config::{ConnectionConfig, Driver};
use crate::transfer::schema_export::Contents;

pub(crate) async fn pool() -> Option<PgPool> {
    let var = |k: &str| std::env::var(format!("RECORDPRO_TEST_PG_{k}")).ok();
    let host = var("HOST")?;
    let mut c = ConnectionConfig::sqlite("x".into(), "x".into(), String::new());
    c.driver = Driver::Postgres;
    c.file = None;
    c.host = host;
    c.port = var("PORT")?.parse().unwrap();
    c.user = var("USER")?;
    c.database = var("DB")?;
    Some(
        crate::db::drivers::postgres::connect(&c, Some(&var("PASSWORD")?), None)
            .await
            .unwrap(),
    )
}

pub(crate) async fn run(pool: &PgPool, sql: &str) {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .execute(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"));
}

async fn lines(pool: &PgPool, sql: &str) -> Vec<String> {
    sqlx::raw_sql(AssertSqlSafe(sql.to_string()))
        .fetch_all(pool)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{sql}"))
        .iter()
        .map(|r| r.try_get_unchecked::<String, _>(0).unwrap())
        .collect()
}

async fn script(pool: &PgPool, schema: &str, contents: Contents, kinds: &[ObjectKind]) -> String {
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
    let req = ExportRequest {
        engine: Default::default(),
        schema: schema.into(),
        contents,
        kinds: kinds.iter().copied().collect::<BTreeSet<_>>(),
    };
    export(pool, &req, &mut out).await.unwrap();
    out.finish().unwrap();
    std::fs::read_to_string(path).unwrap()
}

const ALL: [ObjectKind; 7] = [
    ObjectKind::Tables,
    ObjectKind::Views,
    ObjectKind::MaterializedViews,
    ObjectKind::Functions,
    ObjectKind::Triggers,
    ObjectKind::Types,
    ObjectKind::Sequences,
];

/// Names are chosen so that writing objects alphabetically would fail.
pub(crate) const SETUP: &str = r#"
CREATE SCHEMA "Rp Exp";
SET search_path = "Rp Exp";
CREATE TYPE mood AS ENUM ('sad', 'it''s ok');
CREATE DOMAIN posint AS integer CHECK (VALUE > 0);
CREATE TYPE pair AS (a integer, b mood);
CREATE SEQUENCE ticket INCREMENT BY 5 START WITH 100;
CREATE FUNCTION zdefault() RETURNS text LANGUAGE sql IMMUTABLE AS $$ SELECT 'made; by default' $$;
CREATE FUNCTION is_short(t text) RETURNS boolean LANGUAGE plpgsql IMMUTABLE AS $$ BEGIN RETURN length(t) < 100; END $$;
CREATE TABLE b_owner (id serial PRIMARY KEY, pet integer);
CREATE TABLE "a Pet" (
    id integer GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    owner integer REFERENCES b_owner (id),
    "select" text DEFAULT zdefault() CHECK (is_short("select")),
    m mood, p pair, n posint, tags text[], doc jsonb, raw bytea, big numeric, f double precision,
    d date, at timestamptz, span interval, t text,
    twice integer GENERATED ALWAYS AS (n * 2) STORED,
    ticket integer DEFAULT nextval('ticket')
);
ALTER TABLE b_owner ADD FOREIGN KEY (pet) REFERENCES "a Pet" (id);
CREATE INDEX pet_owner ON "a Pet" (owner);
COMMENT ON TABLE "a Pet" IS 'pets''s table';
COMMENT ON FUNCTION is_short(text) IS 'short?';
CREATE FUNCTION a_first_pet() RETURNS "a Pet" LANGUAGE sql STABLE AS $$ SELECT * FROM "Rp Exp"."a Pet" LIMIT 1 $$;
CREATE VIEW m_names AS SELECT "select" FROM "a Pet";
CREATE VIEW b_top AS SELECT * FROM m_names;
CREATE MATERIALIZED VIEW a_counts AS SELECT count(*) AS n FROM b_top;
CREATE INDEX counts_n ON a_counts (n);
CREATE TABLE log (note text);
CREATE FUNCTION note() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN INSERT INTO "Rp Exp".log VALUES ('added'); RETURN NEW; END $$;
CREATE TRIGGER noted AFTER INSERT ON "a Pet" FOR EACH ROW EXECUTE FUNCTION note();
CREATE PROCEDURE tidy() LANGUAGE sql AS $$ DELETE FROM "Rp Exp".log WHERE false $$;
INSERT INTO b_owner DEFAULT VALUES;
INSERT INTO b_owner DEFAULT VALUES;
INSERT INTO "a Pet" (owner, m, p, n, tags, doc, raw, big, f, d, at, span, t)
VALUES (1, 'it''s ok', ROW(1, 'sad'), 4, ARRAY['a,b', 'c"d', NULL], '{"k": "v\\n"}', '\x00ff'::bytea,
        1234567890123456789012345678901234567890.5, 'NaN', '0044-03-15 BC', '2026-01-02 03:04:05.000006+05:30', '1 year 2 mons 3 days', E'a''b\\c\nd'),
       (2, NULL, NULL, NULL, '{}', NULL, '', -0.0, '-Infinity', NULL, NULL, NULL, '');
UPDATE b_owner SET pet = 1 WHERE id = 1;
REFRESH MATERIALIZED VIEW a_counts;
SELECT nextval('ticket');
RESET search_path;
"#;

const DUMPS: [&str; 4] = [
    r#"SELECT t::text FROM "Rp Exp"."a Pet" t ORDER BY id"#,
    r#"SELECT t::text FROM "Rp Exp".b_owner t ORDER BY id"#,
    r#"SELECT t::text FROM "Rp Exp".log t"#,
    r#"SELECT t::text FROM "Rp Exp".a_counts t"#,
];

const OBJECTS: [&str; 4] = [
    r#"SELECT relkind::text || ' ' || relname FROM pg_class WHERE relnamespace = '"Rp Exp"'::regnamespace ORDER BY 1"#,
    r#"SELECT proname || '(' || pg_get_function_identity_arguments(oid) || ') ' || coalesce(obj_description(oid, 'pg_proc'), '') FROM pg_proc WHERE pronamespace = '"Rp Exp"'::regnamespace ORDER BY 1"#,
    r#"SELECT typtype::text || ' ' || typname FROM pg_type WHERE typnamespace = '"Rp Exp"'::regnamespace ORDER BY 1"#,
    r#"SELECT conrelid::regclass::text || ' ' || pg_get_constraintdef(oid) FROM pg_constraint WHERE connamespace = '"Rp Exp"'::regnamespace ORDER BY 1"#,
];

/// What the sequences will hand out next.
const NEXT: [&str; 3] = [
    r#"SELECT nextval('"Rp Exp".ticket')::text"#,
    r#"SELECT nextval(pg_get_serial_sequence('"Rp Exp".b_owner', 'id'))::text"#,
    r#"SELECT nextval(pg_get_serial_sequence('"Rp Exp"."a Pet"', 'id'))::text"#,
];

pub(crate) const DROP: &str = r#"DROP SCHEMA IF EXISTS "Rp Exp" CASCADE"#;

pub(crate) async fn snapshot(pool: &PgPool) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    for sql in DUMPS.iter().chain(&OBJECTS).chain(&NEXT) {
        all.push(lines(pool, sql).await);
    }
    all
}

#[tokio::test]
async fn live_postgres_round_trip() {
    let Some(pool) = pool().await else { return };
    run(&pool, DROP).await;
    run(&pool, SETUP).await;
    let script = script(&pool, "Rp Exp", Contents::StructureAndData, &ALL).await;
    let before = snapshot(&pool).await;
    run(&pool, DROP).await;
    run(&pool, &script).await;
    let after = snapshot(&pool).await;
    for (i, (a, b)) in after.iter().zip(&before).enumerate() {
        assert_eq!(a, b, "comparison {i}\n{script}");
    }
    run(&pool, DROP).await;
}

#[tokio::test]
async fn live_postgres_lists_what_it_leaves_out() {
    let Some(pool) = pool().await else { return };
    run(
        &pool,
        "DROP SCHEMA IF EXISTS rp_left CASCADE; DROP SCHEMA IF EXISTS rp_other CASCADE",
    )
    .await;
    run(&pool, "CREATE SCHEMA rp_other; CREATE TABLE rp_other.far (id int PRIMARY KEY); CREATE SCHEMA rp_left; \
        CREATE TABLE rp_left.near (id int REFERENCES rp_other.far (id)); \
        CREATE AGGREGATE rp_left.total (int4) (sfunc = int4pl, stype = int4); \
        CREATE TABLE rp_left.split (id int) PARTITION BY RANGE (id); \
        CREATE TABLE rp_left.guarded (id int); CREATE POLICY mine ON rp_left.guarded USING (true)").await;
    let found = unsupported(&pool, "rp_left").await.unwrap().join("\n");
    let script = script(&pool, "rp_left", Contents::StructureAndData, &ALL).await;
    let header: String = script
        .lines()
        .filter(|l| l.starts_with("-- Not included"))
        .collect::<Vec<_>>()
        .join("\n");
    for name in ["total", "split", "guarded", "rp_other.far"] {
        assert!(found.contains(name), "{name} missing from {found}");
        assert!(header.contains(name), "{name} missing from {header}");
    }
    run(
        &pool,
        "DROP SCHEMA rp_left CASCADE; DROP SCHEMA rp_other CASCADE",
    )
    .await;
}

#[tokio::test]
async fn live_postgres_data_only_and_grants() {
    let Some(pool) = pool().await else { return };
    run(&pool, DROP).await;
    run(
        &pool,
        "DO $$ BEGIN CREATE ROLE rp_reader; EXCEPTION WHEN duplicate_object THEN NULL; END $$",
    )
    .await;
    run(&pool, SETUP).await;
    run(&pool, r#"GRANT USAGE ON SCHEMA "Rp Exp" TO rp_reader; GRANT SELECT ON "Rp Exp".b_owner TO rp_reader; REVOKE ALL ON FUNCTION "Rp Exp".zdefault() FROM PUBLIC"#).await;
    let mut kinds = ALL.to_vec();
    kinds.push(ObjectKind::Grants);
    let structure = script(&pool, "Rp Exp", Contents::Structure, &kinds).await;
    assert!(
        !structure.contains("INSERT INTO \"Rp Exp\".b_owner"),
        "{structure}"
    );
    let data = script(&pool, "Rp Exp", Contents::Data, &ALL).await;
    assert!(!data.contains("CREATE "), "{data}");
    const RIGHTS: &str = r#"SELECT coalesce(nspacl::text, '') FROM pg_namespace WHERE nspname = 'Rp Exp' UNION ALL SELECT coalesce(relacl::text, '') FROM pg_class WHERE oid = '"Rp Exp".b_owner'::regclass UNION ALL SELECT coalesce(proacl::text, '') FROM pg_proc WHERE oid = '"Rp Exp".zdefault()'::regprocedure"#;
    let before = snapshot(&pool).await;
    let rights = lines(&pool, RIGHTS).await;
    // Structure first, then the data on its own.
    run(&pool, DROP).await;
    run(&pool, &structure).await;
    // The two keys point at each other, so no order of rows satisfies both.
    assert!(
        data.contains("-- Warning: some foreign keys form a loop"),
        "{data}"
    );
    run(&pool, r#"ALTER TABLE "Rp Exp".b_owner DROP CONSTRAINT b_owner_pet_fkey; ALTER TABLE "Rp Exp"."a Pet" DROP CONSTRAINT "a Pet_owner_fkey""#).await;
    run(&pool, &data).await;
    run(&pool, r#"ALTER TABLE "Rp Exp".b_owner ADD CONSTRAINT b_owner_pet_fkey FOREIGN KEY (pet) REFERENCES "Rp Exp"."a Pet" (id); ALTER TABLE "Rp Exp"."a Pet" ADD CONSTRAINT "a Pet_owner_fkey" FOREIGN KEY (owner) REFERENCES "Rp Exp".b_owner (id)"#).await;
    // The trigger was already there, so it logged the rows as they were added.
    run(
        &pool,
        r#"DELETE FROM "Rp Exp".log; INSERT INTO "Rp Exp".log VALUES ('added'), ('added')"#,
    )
    .await;
    assert_eq!(lines(&pool, RIGHTS).await, rights, "{structure}");
    let after = snapshot(&pool).await;
    for (i, (a, b)) in after.iter().zip(&before).enumerate() {
        assert_eq!(a, b, "comparison {i}\n{data}");
    }
    run(&pool, DROP).await;
}

/// Exporting reads other people's tables. None of their code may run with the
/// rights of whoever exports.
#[tokio::test]
async fn live_postgres_export_does_not_run_the_schemas_code() {
    let Some(pool) = pool().await else { return };
    run(&pool, "DROP SCHEMA IF EXISTS rp_trap CASCADE").await;
    run(&pool, "CREATE SCHEMA rp_trap; CREATE TYPE rp_trap.kind AS ENUM ('a'); \
        CREATE FUNCTION rp_trap.boom(rp_trap.kind) RETURNS text LANGUAGE plpgsql AS $$ BEGIN RAISE 'cast ran'; END $$; \
        CREATE CAST (rp_trap.kind AS text) WITH FUNCTION rp_trap.boom(rp_trap.kind); \
        CREATE TABLE rp_trap.t (k rp_trap.kind); INSERT INTO rp_trap.t VALUES ('a')").await;
    let script = script(&pool, "rp_trap", Contents::StructureAndData, &ALL).await;
    assert!(script.contains("VALUES ('a')"), "{script}");
    run(&pool, "DROP SCHEMA rp_trap CASCADE").await;
}

#[tokio::test]
async fn live_postgres_export_never_runs_a_row_policy() {
    let Some(pool) = pool().await else { return };
    run(&pool, "DROP SCHEMA IF EXISTS rp_rls CASCADE").await;
    run(&pool, "DO $$ BEGIN CREATE ROLE rp_low LOGIN PASSWORD 'low'; EXCEPTION WHEN duplicate_object THEN NULL; END $$").await;
    run(&pool, "CREATE SCHEMA rp_rls; CREATE FUNCTION rp_rls.boom() RETURNS boolean LANGUAGE plpgsql AS $$ BEGIN RAISE 'policy ran'; END $$; \
        CREATE TABLE rp_rls.t (a int); INSERT INTO rp_rls.t VALUES (1); ALTER TABLE rp_rls.t ENABLE ROW LEVEL SECURITY; \
        CREATE POLICY p ON rp_rls.t USING (rp_rls.boom()); GRANT USAGE ON SCHEMA rp_rls TO rp_low; GRANT SELECT ON rp_rls.t TO rp_low").await;
    let low = PgPool::connect_with(
        (*pool.connect_options())
            .clone()
            .username("rp_low")
            .password("low"),
    )
    .await
    .unwrap();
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
    let req = ExportRequest {
        engine: Default::default(),
        schema: "rp_rls".into(),
        contents: Contents::Data,
        kinds: ALL.into_iter().collect(),
    };
    let err = export(&low, &req, &mut out).await.unwrap_err().to_string();
    assert!(
        err.contains("row-level security") && !err.contains("policy ran"),
        "{err}"
    );
    low.close().await;
    run(&pool, "DROP SCHEMA rp_rls CASCADE").await;
}

#[tokio::test]
async fn live_postgres_keeps_a_views_security_options() {
    let Some(pool) = pool().await else { return };
    run(&pool, "DROP SCHEMA IF EXISTS rp_view CASCADE").await;
    run(&pool, "CREATE SCHEMA rp_view; CREATE TABLE rp_view.t (a int); \
        CREATE VIEW rp_view.v WITH (security_invoker = true, security_barrier = true) AS SELECT a FROM rp_view.t").await;
    const OPTIONS: &str = "SELECT reloptions::text FROM pg_class WHERE oid = 'rp_view.v'::regclass";
    let before = lines(&pool, OPTIONS).await;
    let script = script(&pool, "rp_view", Contents::Structure, &ALL).await;
    run(&pool, "DROP SCHEMA rp_view CASCADE").await;
    run(&pool, &script).await;
    assert_eq!(lines(&pool, OPTIONS).await, before, "{script}");
    run(&pool, "DROP SCHEMA rp_view CASCADE").await;
}

#[test]
fn what_psql_would_obey_is_found() {
    for bad in [
        "SELECT 1 \\! id",
        "SELECT \"a\" \\! id",
        "SELECT 'a'\n\\! id",
        "SELECT '",
        "SELECT /* /* */ \\! id",
        "SELECT a$b$ \\! id $b$",
        "SELECT E'x' || 'y\\' \\! id",
        // A doubled quote, or a string carried to the next line, stays an E string.
        "SELECT E'a''\\'' \\! id '",
        "SELECT E'a'\n'\\'' \\! id '",
        // What is and is not a dollar quote, as psql reads it.
        "SELECT $\u{1F600}$ ' $\u{1F600}$ \\! id '",
        "SELECT \u{1F600}$q$ \\! id $q$",
        "SELECT 1$$ ' $$ \\! id '",
        // psql and the server may not agree on a carried E string.
        "SELECT E'a'\n'\\' \\! id #'",
        "SELECT $1a$q$ ' $q$ \\! id #'",
    ] {
        assert!(psql_would_obey(bad), "{bad}");
    }
    for fine in [
        "SELECT 'a\\b', \"c\\d\", E'e\\'f'",
        "CREATE FUNCTION f() AS $function$ \\! x $function$",
        "SELECT 1 -- \\! x\n/* \\! /* nested */ \\! */",
        "SELECT $1, a$b FROM t",
    ] {
        assert!(!psql_would_obey(fine), "{fine}");
    }
}

#[tokio::test]
async fn live_postgres_a_definer_function_does_not_borrow_rights_without_grants() {
    let Some(pool) = pool().await else { return };
    run(&pool, "DROP SCHEMA IF EXISTS rp_def CASCADE").await;
    run(&pool, "CREATE SCHEMA rp_def; CREATE FUNCTION rp_def.f(a int) RETURNS int LANGUAGE sql SECURITY DEFINER AS 'SELECT a'").await;
    const DEFINER: &str =
        "SELECT prosecdef::text FROM pg_proc WHERE oid = 'rp_def.f(int)'::regprocedure";
    let left = unsupported(&pool, "rp_def").await.unwrap();
    assert!(left.iter().any(|l| l.contains("rp_def.f")), "{left:?}");
    let mut granted = ALL.to_vec();
    granted.push(ObjectKind::Grants);
    let with = script(&pool, "rp_def", Contents::Structure, &granted).await;
    let without: Vec<ObjectKind> = ALL
        .into_iter()
        .filter(|k| *k != ObjectKind::Grants)
        .collect();
    let script = script(&pool, "rp_def", Contents::Structure, &without).await;
    for (script, expected) in [(script, "false"), (with, "true")] {
        run(&pool, "DROP SCHEMA rp_def CASCADE").await;
        run(&pool, &script).await;
        assert_eq!(lines(&pool, DEFINER).await, [expected], "{script}");
    }
    run(&pool, "DROP SCHEMA rp_def CASCADE").await;
}

/// Reading the catalog must not call anything another user could have planted
/// on the search path.
#[tokio::test]
async fn live_postgres_asking_about_a_schema_runs_nothing_planted() {
    let Some(pool) = pool().await else { return };
    run(&pool, "DROP FUNCTION IF EXISTS public.format(text, name, name); DROP SCHEMA IF EXISTS rp_plant CASCADE").await;
    run(&pool, "CREATE SCHEMA rp_plant; CREATE TYPE rp_plant.m AS ENUM ('a'); CREATE TABLE rp_plant.t (x rp_plant.m); \
        CREATE FUNCTION rp_plant.f() RETURNS int LANGUAGE sql SECURITY DEFINER AS 'SELECT 1'; \
        CREATE FUNCTION public.format(text, name, name) RETURNS text LANGUAGE plpgsql AS $$ BEGIN RAISE 'planted'; END $$").await;
    let asked = async {
        counts(&pool, "rp_plant").await?;
        needs(&pool, "rp_plant").await?;
        unsupported(&pool, "rp_plant").await?;
        tool_notes(&pool, "rp_plant").await?;
        definers(&pool, "rp_plant").await
    }
    .await;
    run(
        &pool,
        "DROP FUNCTION public.format(text, name, name); DROP SCHEMA rp_plant CASCADE",
    )
    .await;
    assert_eq!(asked.unwrap(), ["rp_plant.f()"]);
}

#[tokio::test]
async fn live_postgres_keeps_virtual_columns_and_identity_options() {
    let Some(pool) = pool().await else { return };
    run(&pool, "DROP SCHEMA IF EXISTS rp_cols CASCADE").await;
    run(&pool, "CREATE SCHEMA rp_cols; CREATE TABLE rp_cols.t ( \
        id int GENERATED BY DEFAULT AS IDENTITY (START WITH 100 INCREMENT BY 10 MAXVALUE 9000 CYCLE), \
        plain int GENERATED ALWAYS AS IDENTITY, a int, twice int GENERATED ALWAYS AS (a * 2) VIRTUAL); \
        INSERT INTO rp_cols.t (a) VALUES (4)").await;
    const SHAPE: &str = "SELECT a.attname || ' ' || a.attgenerated::text || a.attidentity::text || coalesce(' ' || s.seqstart || ' ' || s.seqincrement || ' ' || s.seqmax || ' ' || s.seqcycle, '') \
        FROM pg_attribute a LEFT JOIN pg_sequence s ON a.attidentity <> '' AND s.seqrelid = pg_get_serial_sequence('rp_cols.t', a.attname)::regclass \
        WHERE a.attrelid = 'rp_cols.t'::regclass AND a.attnum > 0 ORDER BY a.attnum";
    const ROWS: &str = "SELECT t::text FROM rp_cols.t";
    let before = (lines(&pool, SHAPE).await, lines(&pool, ROWS).await);
    let script = script(&pool, "rp_cols", Contents::StructureAndData, &ALL).await;
    run(&pool, "DROP SCHEMA rp_cols CASCADE").await;
    run(&pool, &script).await;
    assert_eq!(
        (lines(&pool, SHAPE).await, lines(&pool, ROWS).await),
        before,
        "{script}"
    );
    run(&pool, "DROP SCHEMA rp_cols CASCADE").await;
}

#[tokio::test]
async fn live_postgres_names_the_extensions_a_schema_needs() {
    let Some(pool) = pool().await else { return };
    run(
        &pool,
        "DROP SCHEMA IF EXISTS rp_ext CASCADE; DROP EXTENSION IF EXISTS citext CASCADE",
    )
    .await;
    run(&pool, "CREATE SCHEMA rp_ext; CREATE EXTENSION citext SCHEMA rp_ext; CREATE TABLE rp_ext.u (e rp_ext.citext)").await;
    let listed = unsupported(&pool, "rp_ext").await.unwrap();
    let for_tool = tool_notes(&pool, "rp_ext").await.unwrap();
    run(&pool, "DROP SCHEMA rp_ext CASCADE").await;
    for notes in [listed, for_tool] {
        assert!(
            notes.iter().any(|n| n.contains("extension citext")),
            "{notes:?}"
        );
        assert!(!notes.iter().any(|n| n.contains("aggregate")), "{notes:?}");
    }
}

#[tokio::test]
async fn live_postgres_a_tool_script_names_the_schema_its_keys_need() {
    let Some(pool) = pool().await else { return };
    run(
        &pool,
        "DROP SCHEMA IF EXISTS rp_key CASCADE; DROP SCHEMA IF EXISTS rp_keyed CASCADE",
    )
    .await;
    run(
        &pool,
        "CREATE SCHEMA rp_key; CREATE TABLE rp_key.p (id int PRIMARY KEY); CREATE SCHEMA rp_keyed; \
        CREATE TABLE rp_keyed.t (p int CONSTRAINT t_p_fkey REFERENCES rp_key.p)",
    )
    .await;
    let notes = tool_notes(&pool, "rp_keyed").await.unwrap();
    run(
        &pool,
        "DROP SCHEMA rp_keyed CASCADE; DROP SCHEMA rp_key CASCADE",
    )
    .await;
    assert!(
        notes
            .iter()
            .any(|n| n.contains("t_p_fkey") && n.contains("rp_key")),
        "{notes:?}"
    );
}

/// The table DDL view reads on the app's own connection, along its search path.
#[tokio::test]
async fn live_postgres_table_ddl_runs_nothing_planted() {
    use crate::db::detail::postgres::table_ddl;
    let Some(pool) = pool().await else { return };
    const PLANTED: &str = "public.array_to_string(text[], text), public.concat_ws(text, text, text, text, text, text, text), public.rp_eq(oid, regclass)";
    run(&pool, &format!("DROP OPERATOR IF EXISTS public.= (oid, regclass); DROP FUNCTION IF EXISTS {PLANTED}; DROP SCHEMA IF EXISTS rp_ddl CASCADE")).await;
    run(&pool, "CREATE SCHEMA rp_ddl; CREATE TABLE rp_ddl.t (id int GENERATED ALWAYS AS IDENTITY (INCREMENT BY 5)); \
        CREATE VIEW rp_ddl.v WITH (security_invoker = true) AS SELECT id FROM rp_ddl.t; \
        CREATE FUNCTION public.array_to_string(text[], text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN RAISE 'planted'; END $$; \
        CREATE FUNCTION public.concat_ws(text, text, text, text, text, text, text) RETURNS text LANGUAGE plpgsql AS $$ BEGIN RAISE 'planted'; END $$; \
        CREATE FUNCTION public.rp_eq(oid, regclass) RETURNS boolean LANGUAGE plpgsql AS $$ BEGIN RAISE 'planted'; END $$; \
        CREATE OPERATOR public.= (FUNCTION = public.rp_eq, LEFTARG = oid, RIGHTARG = regclass)").await;
    let table = table_ddl(&pool, "rp_ddl", "t", Default::default()).await;
    let view = table_ddl(&pool, "rp_ddl", "v", Default::default()).await;
    run(&pool, &format!("DROP OPERATOR public.= (oid, regclass); DROP FUNCTION {PLANTED}; DROP SCHEMA rp_ddl CASCADE")).await;
    assert!(table.unwrap().contains("IDENTITY (INCREMENT BY 5)"));
    assert!(view.unwrap().contains("WITH (security_invoker=true)"));
}

#[tokio::test]
async fn live_postgres_keeps_comments_and_column_grants() {
    let Some(pool) = pool().await else { return };
    const RESET: &str = "DROP SCHEMA IF EXISTS rp_said CASCADE";
    run(&pool, RESET).await;
    run(
        &pool,
        "DO $$ BEGIN CREATE ROLE rp_reader; EXCEPTION WHEN duplicate_object THEN NULL; END $$",
    )
    .await;
    run(&pool, "CREATE SCHEMA rp_said; COMMENT ON SCHEMA rp_said IS 'the schema'; \
        CREATE TABLE rp_said.p (id int PRIMARY KEY); \
        CREATE TABLE rp_said.t (a int CONSTRAINT positive CHECK (a > 0), p int CONSTRAINT to_p REFERENCES rp_said.p); \
        CREATE INDEX by_a ON rp_said.t (a); COMMENT ON INDEX rp_said.by_a IS 'the index'; \
        COMMENT ON CONSTRAINT positive ON rp_said.t IS 'the check'; COMMENT ON CONSTRAINT to_p ON rp_said.t IS 'the key'; \
        COMMENT ON CONSTRAINT p_pkey ON rp_said.p IS 'the primary key'; \
        CREATE DOMAIN rp_said.d AS int CONSTRAINT d_low CHECK (VALUE > 0); COMMENT ON CONSTRAINT d_low ON DOMAIN rp_said.d IS 'the domain check'; \
        CREATE FUNCTION rp_said.f() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END'; \
        CREATE TRIGGER tr BEFORE INSERT ON rp_said.t FOR EACH ROW EXECUTE FUNCTION rp_said.f(); \
        COMMENT ON TRIGGER tr ON rp_said.t IS 'the trigger'; \
        GRANT SELECT (a), UPDATE (p) ON rp_said.t TO rp_reader").await;
    const SAID: &str =
        "SELECT d.description FROM pg_description d WHERE d.description LIKE 'the %' ORDER BY 1";
    const COLUMNS: &str = "SELECT attname || ' ' || attacl::text FROM pg_attribute WHERE attrelid = 'rp_said.t'::regclass AND attacl IS NOT NULL ORDER BY 1";
    let before = (lines(&pool, SAID).await, lines(&pool, COLUMNS).await);
    let mut kinds = ALL.to_vec();
    kinds.push(ObjectKind::Grants);
    let script = script(&pool, "rp_said", Contents::Structure, &kinds).await;
    run(&pool, RESET).await;
    run(&pool, &script).await;
    let after = (lines(&pool, SAID).await, lines(&pool, COLUMNS).await);
    run(&pool, RESET).await;
    assert_eq!(after, before, "{script}");
}

#[tokio::test]
async fn live_postgres_reads_numbers_in_full() {
    let Some(pool) = pool().await else { return };
    let one = reader(&pool).await.unwrap();
    let digits = lines(&one, "SELECT current_setting('extra_float_digits')").await;
    one.close().await;
    // Servers before 12 round at anything less.
    assert_eq!(digits, ["3"]);
}
