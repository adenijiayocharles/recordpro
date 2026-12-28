//! PostgreSQL, without any outside tool. Everything is read on one read-only
//! transaction with an empty `search_path`, so the server writes every name in
//! full, and objects are created in the order `pg_depend` says they need.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt;
use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};
use sqlx::{AssertSqlSafe, Row};

use crate::db::detail::DdlOptions;
use crate::db::detail::postgres::{qi, table_ddl_parts};
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::data::Inserts;
use crate::transfer::schema_export::order;
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::{ExportRequest, ObjectKind};

/// The session the export reads with.
const SESSION: &str = "SET search_path = ''; SET DateStyle = 'ISO, YMD'; SET IntervalStyle = 'postgres'; \
    SET bytea_output = 'hex'; SET extra_float_digits = 3; SET statement_timeout = 0; \
    SET default_transaction_read_only = on; SET row_security = off; \
    SELECT pg_catalog.set_config(name, 'view, foreign-table', false) FROM pg_catalog.pg_settings WHERE name = 'restrict_nonsystem_relation_kind'";

/// Every catalog row of the schema that can carry a dependency, mapped to the
/// object it is part of: `r` a table or view, `t` a type, `p` a function.
const MEMBERS: &str = "WITH member(classid, objid, kind, oid) AS ( \
    SELECT 'pg_class'::regclass, oid, 'r', oid FROM pg_class WHERE relnamespace = $1::oid AND relkind IN ('r', 'v', 'm', 'S') \
    UNION ALL SELECT 'pg_class'::regclass, oid, 't', reltype FROM pg_class WHERE relnamespace = $1::oid AND relkind = 'c' \
    UNION ALL SELECT 'pg_type'::regclass, m.oid, CASE WHEN c.relkind IN ('r', 'v', 'm') THEN 'r' ELSE 't' END, \
        CASE WHEN c.relkind IN ('r', 'v', 'm') THEN c.oid ELSE t.oid END \
        FROM pg_type t LEFT JOIN pg_class c ON c.oid = t.typrelid CROSS JOIN LATERAL (VALUES (t.oid), (t.typarray)) m(oid) \
        WHERE t.typnamespace = $1::oid AND m.oid <> 0 AND NOT (t.typelem <> 0 AND t.typlen = -1) \
    UNION ALL SELECT 'pg_proc'::regclass, oid, 'p', oid FROM pg_proc WHERE pronamespace = $1::oid \
    UNION ALL SELECT 'pg_attrdef'::regclass, d.oid, 'r', d.adrelid FROM pg_attrdef d JOIN pg_class c ON c.oid = d.adrelid WHERE c.relnamespace = $1::oid \
    UNION ALL SELECT 'pg_constraint'::regclass, oid, CASE WHEN conrelid <> 0 THEN 'r' ELSE 't' END, \
        CASE WHEN conrelid <> 0 THEN conrelid ELSE contypid END FROM pg_constraint WHERE connamespace = $1::oid AND contype <> 'f' \
    UNION ALL SELECT 'pg_rewrite'::regclass, w.oid, 'r', w.ev_class FROM pg_rewrite w JOIN pg_class c ON c.oid = w.ev_class WHERE c.relnamespace = $1::oid ) ";

const NOT_FROM_EXTENSION: &str =
    "NOT EXISTS (SELECT 1 FROM pg_depend e WHERE e.objid = o.oid AND e.deptype = 'e')";

type Key = (char, i64);

struct Object {
    key: Key,
    name: String,
    /// The statement that creates it.
    sql: String,
}

struct Relation {
    oid: i64,
    name: String,
    /// `r`, `v` or `m`.
    kind: String,
}

fn get<'r, T>(row: &'r PgRow, i: usize) -> AppResult<T>
where
    T: sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
{
    Ok(row.try_get(i)?)
}

async fn query(pool: &PgPool, sql: &str, schema: i64) -> AppResult<Vec<PgRow>> {
    Ok(sqlx::query(AssertSqlSafe(sql.to_string()))
        .bind(schema)
        .fetch_all(pool)
        .await?)
}

/// `(oid, text)` rows.
async fn pairs(pool: &PgPool, sql: &str, schema: i64) -> AppResult<Vec<(i64, String)>> {
    query(pool, sql, schema)
        .await?
        .iter()
        .map(|r| Ok((get(r, 0)?, get(r, 1)?)))
        .collect()
}

async fn schema_oid(pool: &PgPool, schema: &str) -> AppResult<i64> {
    sqlx::query("SELECT oid::int8 FROM pg_namespace WHERE nspname = $1")
        .bind(schema)
        .fetch_optional(pool)
        .await?
        .map(|r| get(&r, 0))
        .transpose()?
        .ok_or_else(|| AppError::Invalid(format!("There is no schema named {schema}")))
}

async fn unsupported_on(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    let oid = schema_oid(pool, schema).await?;
    let direct = "SELECT format('aggregate %I', proname) FROM pg_proc o WHERE pronamespace = $1::oid AND prokind = 'a' \
            AND NOT EXISTS (SELECT 1 FROM pg_depend e WHERE e.classid = 'pg_proc'::regclass AND e.objid = o.oid AND e.deptype = 'e') \
        UNION ALL SELECT format(CASE WHEN relispartition THEN 'partition %I and its rows' WHEN relkind = 'p' THEN 'partitioned table %I and its rows' \
            WHEN relkind = 'f' THEN 'foreign table %I' ELSE 'inherited table %I and its rows' END, relname) FROM pg_class c \
            WHERE relnamespace = $1::oid AND relkind IN ('r', 'p', 'f') AND (relispartition OR relkind <> 'r' OR EXISTS (SELECT 1 FROM pg_inherits WHERE inhrelid = c.oid)) \
        UNION ALL SELECT format('row security on %I', relname) FROM pg_class c WHERE relnamespace = $1::oid \
            AND (relrowsecurity OR EXISTS (SELECT 1 FROM pg_policy WHERE polrelid = c.oid)) \
        UNION ALL SELECT format('UNLOGGED on table %I', relname) FROM pg_class WHERE relnamespace = $1::oid AND relkind = 'r' AND relpersistence = 'u' \
        UNION ALL SELECT format('rule %I on %I', w.rulename, c.relname) FROM pg_rewrite w JOIN pg_class c ON c.oid = w.ev_class \
            WHERE c.relnamespace = $1::oid AND w.rulename <> '_RETURN' \
        UNION ALL SELECT format('collation of column %I.%I', c.relname, a.attname) FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid \
            JOIN pg_type t ON t.oid = a.atttypid WHERE c.relnamespace = $1::oid AND c.relkind = 'r' AND a.attnum > 0 AND NOT a.attisdropped AND a.attcollation <> t.typcollation \
        UNION ALL SELECT format('foreign key %I on %I, which points to %I.%I', k.conname, c.relname, n.nspname, f.relname) FROM pg_constraint k \
            JOIN pg_class c ON c.oid = k.conrelid JOIN pg_class f ON f.oid = k.confrelid JOIN pg_namespace n ON n.oid = f.relnamespace \
            WHERE k.contype = 'f' AND c.relnamespace = $1::oid AND f.relnamespace <> $1::oid";
    let mut found = Vec::new();
    for row in query(pool, direct, oid).await? {
        found.push(get::<String>(&row, 0)?);
    }
    found.extend(outside_on(pool, schema).await?);
    Ok(found)
}

/// What no script of this one schema can bring with it, whoever writes it:
/// things in other schemas and extensions that it uses, and definer rights.
async fn outside_on(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    let oid = schema_oid(pool, schema).await?;
    let extensions = format!(
        "{MEMBERS} SELECT format('the extension %I, which must be installed first', e.extname) FROM pg_extension e \
         WHERE e.extname <> 'plpgsql' AND (e.extnamespace = $1::oid OR EXISTS (SELECT 1 FROM pg_depend d \
             JOIN member m ON m.classid = d.classid AND m.objid = d.objid \
             JOIN pg_depend x ON x.classid = d.refclassid AND x.objid = d.refobjid AND x.deptype = 'e' \
             WHERE x.refclassid = 'pg_extension'::regclass AND x.refobjid = e.oid)) ORDER BY 1"
    );
    let used = format!(
        "{MEMBERS} SELECT DISTINCT 'another schema''s ' || pg_describe_object(d.refclassid, d.refobjid, 0) || ', which is used here' \
         FROM pg_depend d JOIN member m ON m.classid = d.classid AND m.objid = d.objid \
         JOIN (SELECT 'pg_class'::regclass AS classid, oid, relnamespace AS ns FROM pg_class \
               UNION ALL SELECT 'pg_type'::regclass, oid, typnamespace FROM pg_type \
               UNION ALL SELECT 'pg_proc'::regclass, oid, pronamespace FROM pg_proc) x ON x.classid = d.refclassid AND x.oid = d.refobjid \
         JOIN pg_namespace n ON n.oid = x.ns \
         WHERE x.ns <> $1::oid AND n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast')"
    );
    let mut found = Vec::new();
    for sql in [&extensions, &used] {
        for row in query(pool, sql, oid).await? {
            found.push(get::<String>(&row, 0)?);
        }
    }
    for signature in definers_on(pool, schema).await? {
        found.push(format!(
            "the owner's rights of {signature}: without Grants and owners it runs as its caller"
        ));
    }
    Ok(found)
}

async fn tool_notes_on(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    // `pg_dump` writes these keys, and they fail to load without their target.
    let keys = "SELECT format('schema %I, which foreign key %I on %I points to: load it first', n.nspname, k.conname, c.relname) \
         FROM pg_constraint k JOIN pg_class c ON c.oid = k.conrelid JOIN pg_class f ON f.oid = k.confrelid JOIN pg_namespace n ON n.oid = f.relnamespace \
         WHERE k.contype = 'f' AND c.relnamespace = $1::oid AND f.relnamespace <> $1::oid ORDER BY 1";
    let mut found = outside_on(pool, schema).await?;
    for row in query(pool, keys, schema_oid(pool, schema).await?).await? {
        found.push(get::<String>(&row, 0)?);
    }
    Ok(found)
}

async fn definers_on(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    let sql = "SELECT o.oid::regprocedure::text FROM pg_proc o WHERE o.pronamespace = $1::oid AND o.prosecdef ORDER BY 1";
    let rows = query(pool, sql, schema_oid(pool, schema).await?).await?;
    rows.iter().map(|r| get(r, 0)).collect()
}

async fn counts_on(pool: &PgPool, schema: &str) -> AppResult<Vec<(ObjectKind, u64)>> {
    let oid = schema_oid(pool, schema).await?;
    let relations = relations(pool, oid).await?;
    let of = |kind: &str| relations.iter().filter(|r| r.kind == kind).count() as u64;
    let triggers = query(
        pool,
        "SELECT 1 FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid WHERE c.relnamespace = $1::oid AND NOT t.tgisinternal",
        oid,
    )
    .await?
    .len() as u64;
    Ok(vec![
        (ObjectKind::Tables, of("r")),
        (ObjectKind::Views, of("v")),
        (ObjectKind::MaterializedViews, of("m")),
        (
            ObjectKind::Functions,
            functions(pool, oid).await?.len() as u64,
        ),
        (ObjectKind::Triggers, triggers),
        (ObjectKind::Types, types(pool, oid).await?.len() as u64),
        (
            ObjectKind::Sequences,
            sequences(pool, oid).await?.len() as u64,
        ),
        // Always a choice: there is something to own.
        (ObjectKind::Grants, 1),
    ])
}

async fn needs_on(pool: &PgPool, schema: &str) -> AppResult<Vec<(ObjectKind, ObjectKind)>> {
    let oid = schema_oid(pool, schema).await?;
    let mut kinds: HashMap<Key, ObjectKind> = HashMap::new();
    for r in relations(pool, oid).await? {
        let kind = match r.kind.as_str() {
            "r" => ObjectKind::Tables,
            "v" => ObjectKind::Views,
            _ => ObjectKind::MaterializedViews,
        };
        kinds.insert(('r', r.oid), kind);
    }
    kinds.extend(
        sequences(pool, oid)
            .await?
            .iter()
            .map(|s| (('r', s.0), ObjectKind::Sequences)),
    );
    kinds.extend(
        types(pool, oid)
            .await?
            .iter()
            .map(|t| (('t', t.0), ObjectKind::Types)),
    );
    kinds.extend(
        functions(pool, oid)
            .await?
            .iter()
            .map(|f| (('p', f.0), ObjectKind::Functions)),
    );
    let mut found = std::collections::BTreeSet::new();
    for (a, b) in dependencies(pool, oid).await? {
        if let (Some(&a), Some(&b)) = (kinds.get(&a), kinds.get(&b))
            && a != b
        {
            found.insert((a, b));
        }
    }
    let triggers = query(
        pool,
        "SELECT t.tgfoid::int8, c.relkind::text FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid WHERE c.relnamespace = $1::oid AND NOT t.tgisinternal",
        oid,
    )
    .await?;
    for r in &triggers {
        if kinds.contains_key(&('p', get(r, 0)?)) {
            found.insert((ObjectKind::Triggers, ObjectKind::Functions));
        }
        let on = if get::<String>(r, 1)? == "v" {
            ObjectKind::Views
        } else {
            ObjectKind::Tables
        };
        found.insert((ObjectKind::Triggers, on));
    }
    Ok(found.into_iter().collect())
}

/// One connection of our own with the session above, in a read-only snapshot.
/// Every read of the schema goes through one: on the app's connections, names
/// are looked up along a path where anyone may have planted a function.
async fn reader(pool: &PgPool) -> AppResult<PgPool> {
    // A replacement connection would be outside the transaction, so there is
    // only ever the one.
    let connected = Arc::new(AtomicBool::new(false));
    let one = PgPoolOptions::new()
        .max_connections(1)
        .test_before_acquire(false)
        .max_lifetime(None)
        .idle_timeout(None)
        .after_connect(move |conn, _| {
            let again = connected.swap(true, Ordering::SeqCst);
            Box::pin(async move {
                if again {
                    return Err(sqlx::Error::Protocol(
                        "the export's connection was lost".into(),
                    ));
                }
                sqlx::raw_sql(SESSION).execute(conn).await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await?;
    if let Err(e) = sqlx::raw_sql("BEGIN ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&one)
        .await
    {
        one.close().await;
        return Err(e.into());
    }
    Ok(one)
}

pub async fn export(pool: &PgPool, req: &ExportRequest, out: &mut Output) -> AppResult<()> {
    // With one connection, the reader's transaction covers every read, so
    // structure and rows are all as of the same moment.
    let one = reader(pool).await?;
    let done = write(&one, req, out).await;
    one.close().await;
    done
}

/// What the schema holds that the script will not rebuild.
pub async fn unsupported(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    let one = reader(pool).await?;
    let found = unsupported_on(&one, schema).await;
    one.close().await;
    found
}

/// What a `pg_dump` script of the schema still needs from elsewhere.
pub async fn tool_notes(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    let one = reader(pool).await?;
    let found = tool_notes_on(&one, schema).await;
    one.close().await;
    found
}

/// The signatures of functions that run with their owner's rights, every name
/// written in full so they can be run anywhere.
pub async fn definers(pool: &PgPool, schema: &str) -> AppResult<Vec<String>> {
    let one = reader(pool).await?;
    let found = definers_on(&one, schema).await;
    one.close().await;
    found
}

pub async fn counts(pool: &PgPool, schema: &str) -> AppResult<Vec<(ObjectKind, u64)>> {
    let one = reader(pool).await?;
    let found = counts_on(&one, schema).await;
    one.close().await;
    found
}

/// Which kinds use which, from the objects' real dependencies.
pub async fn needs(pool: &PgPool, schema: &str) -> AppResult<Vec<(ObjectKind, ObjectKind)>> {
    let one = reader(pool).await?;
    let found = needs_on(&one, schema).await;
    one.close().await;
    found
}

async fn types(pool: &PgPool, schema: i64) -> AppResult<Vec<(i64, String, String)>> {
    let sql = format!(
        "SELECT o.oid::int8, format('%I.%I', n.nspname, o.typname), CASE o.typtype \
         WHEN 'e' THEN format('CREATE TYPE %I.%I AS ENUM (%s);', n.nspname, o.typname, \
             (SELECT string_agg(quote_literal(enumlabel), ', ' ORDER BY enumsortorder) FROM pg_enum WHERE enumtypid = o.oid)) \
         WHEN 'd' THEN format('CREATE DOMAIN %I.%I AS %s', n.nspname, o.typname, format_type(o.typbasetype, o.typtypmod)) \
             || coalesce(' DEFAULT ' || o.typdefault, '') || CASE WHEN o.typnotnull THEN ' NOT NULL' ELSE '' END \
             || coalesce((SELECT string_agg(format(' CONSTRAINT %I %s', conname, pg_get_constraintdef(oid)), '' ORDER BY conname) \
                 FROM pg_constraint WHERE contypid = o.oid AND contype = 'c'), '') || ';' \
         WHEN 'r' THEN (SELECT format('CREATE TYPE %I.%I AS RANGE (subtype = %s%s);', n.nspname, o.typname, format_type(rngsubtype, NULL), \
             CASE WHEN rngsubdiff::oid <> 0 THEN ', subtype_diff = ' || rngsubdiff::text ELSE '' END) FROM pg_range WHERE rngtypid = o.oid) \
         ELSE format('CREATE TYPE %I.%I AS (%s);', n.nspname, o.typname, \
             (SELECT string_agg(format('%I %s', attname, format_type(atttypid, atttypmod)), ', ' ORDER BY attnum) \
              FROM pg_attribute WHERE attrelid = o.typrelid AND attnum > 0 AND NOT attisdropped)) END \
         FROM pg_type o JOIN pg_namespace n ON n.oid = o.typnamespace LEFT JOIN pg_class c ON c.oid = o.typrelid \
         WHERE n.oid = $1::oid AND (o.typtype IN ('e', 'd', 'r') OR (o.typtype = 'c' AND c.relkind = 'c')) AND {NOT_FROM_EXTENSION} \
         ORDER BY o.typname"
    );
    triples(pool, &sql, schema).await
}

async fn triples(pool: &PgPool, sql: &str, schema: i64) -> AppResult<Vec<(i64, String, String)>> {
    query(pool, sql, schema)
        .await?
        .iter()
        .map(|r| Ok((get(r, 0)?, get(r, 1)?, get(r, 2)?)))
        .collect()
}

async fn sequences(pool: &PgPool, schema: i64) -> AppResult<Vec<(i64, String, String)>> {
    let sql = "SELECT c.oid::int8, format('%I.%I', n.nspname, c.relname), \
         format('CREATE SEQUENCE %I.%I AS %s INCREMENT BY %s MINVALUE %s MAXVALUE %s START WITH %s CACHE %s%s;', n.nspname, c.relname, \
             format_type(s.seqtypid, NULL), s.seqincrement, s.seqmin, s.seqmax, s.seqstart, s.seqcache, CASE WHEN s.seqcycle THEN ' CYCLE' ELSE '' END) \
         FROM pg_sequence s JOIN pg_class c ON c.oid = s.seqrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.oid = $1::oid AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype IN ('i', 'e')) \
         ORDER BY c.relname";
    triples(pool, sql, schema).await
}

async fn functions(pool: &PgPool, schema: i64) -> AppResult<Vec<(i64, String, String)>> {
    // A range type's constructors belong to the type and are made with it.
    let sql = "SELECT o.oid::int8, format('%I.%I', n.nspname, o.proname), rtrim(pg_get_functiondef(o.oid), E' \\n') || ';' \
         FROM pg_proc o JOIN pg_namespace n ON n.oid = o.pronamespace \
         WHERE n.oid = $1::oid AND o.prokind IN ('f', 'p', 'w') \
           AND NOT EXISTS (SELECT 1 FROM pg_depend e WHERE e.classid = 'pg_proc'::regclass AND e.objid = o.oid AND e.deptype IN ('e', 'i')) \
         ORDER BY o.proname, o.oid";
    triples(pool, sql, schema).await
}

async fn relations(pool: &PgPool, schema: i64) -> AppResult<Vec<Relation>> {
    let sql = format!(
        "SELECT o.oid::int8, o.relname::text, o.relkind::text FROM pg_class o WHERE o.relnamespace = $1::oid AND o.relkind IN ('r', 'v', 'm') \
         AND NOT o.relispartition AND NOT EXISTS (SELECT 1 FROM pg_inherits WHERE inhrelid = o.oid) AND {NOT_FROM_EXTENSION} ORDER BY o.relname"
    );
    Ok(triples(pool, &sql, schema)
        .await?
        .into_iter()
        .map(|(oid, name, kind)| Relation { oid, name, kind })
        .collect())
}

/// `(what needs, what it needs)` between the schema's objects.
async fn dependencies(pool: &PgPool, schema: i64) -> AppResult<Vec<(Key, Key)>> {
    // A sequence "depends" on the column that owns it, which is set afterwards.
    let sql = format!(
        "{MEMBERS} SELECT DISTINCT a.kind, a.oid::int8, b.kind, b.oid::int8 FROM pg_depend d \
         JOIN member a ON a.classid = d.classid AND a.objid = d.objid \
         JOIN member b ON b.classid = d.refclassid AND b.objid = d.refobjid \
         WHERE NOT (d.classid = 'pg_class'::regclass AND d.deptype IN ('a', 'i'))"
    );
    let key = |kind: String, oid: i64| (kind.chars().next().unwrap_or('r'), oid);
    query(pool, &sql, schema)
        .await?
        .iter()
        .map(|r| Ok((key(get(r, 0)?, get(r, 1)?), key(get(r, 2)?, get(r, 3)?))))
        .collect()
}

fn in_order(objects: Vec<Object>, needs: &[(Key, Key)]) -> Vec<Object> {
    let at: HashMap<Key, usize> = objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.key, i))
        .collect();
    let edges: Vec<(usize, usize)> = needs
        .iter()
        .filter_map(|(a, b)| Some((*at.get(a)?, *at.get(b)?)))
        .collect();
    let names: Vec<String> = objects.iter().map(|o| o.name.clone()).collect();
    let mut left: Vec<Option<Object>> = objects.into_iter().map(Some).collect();
    order::sort(&names, &edges)
        .into_iter()
        .filter_map(|i| left[i].take())
        .collect()
}

/// Tables so that, where their keys allow it, each is filled after the ones it
/// points at. The flag says whether some keys could not be honoured.
async fn by_foreign_keys(
    pool: &PgPool,
    schema: i64,
    tables: &mut Vec<(i64, String)>,
) -> AppResult<bool> {
    let keys = query(
        pool,
        "SELECT conrelid::int8, confrelid::int8 FROM pg_constraint WHERE connamespace = $1::oid AND contype = 'f'",
        schema,
    )
    .await?;
    let at: HashMap<i64, usize> = tables.iter().enumerate().map(|(i, t)| (t.0, i)).collect();
    let mut edges = Vec::new();
    for r in &keys {
        if let (Some(&a), Some(&b)) = (at.get(&get(r, 0)?), at.get(&get(r, 1)?)) {
            edges.push((a, b));
        }
    }
    let names: Vec<String> = tables.iter().map(|t| t.1.clone()).collect();
    let sorted = order::sort(&names, &edges);
    let mut position = vec![0; sorted.len()];
    for (place, &i) in sorted.iter().enumerate() {
        position[i] = place;
    }
    let broken = edges.iter().any(|&(a, b)| position[a] <= position[b]);
    *tables = sorted.into_iter().map(|i| tables[i].clone()).collect();
    Ok(broken)
}

async fn rows_of(
    pool: &PgPool,
    schema: &str,
    table: (i64, &str),
    out: &mut Output,
) -> AppResult<()> {
    // Generated columns are worked out again on load.
    let columns = sqlx::query(
        "SELECT attname::text, attidentity::text FROM pg_attribute WHERE attrelid = $1::oid AND attnum > 0 AND NOT attisdropped AND attgenerated = '' ORDER BY attnum",
    )
    .bind(table.0)
    .fetch_all(pool)
    .await?;
    let mut names = Vec::new();
    let mut overriding = "";
    for r in &columns {
        names.push(qi(&get::<String>(r, 0)?));
        if get::<String>(r, 1)? == "a" {
            overriding = " OVERRIDING SYSTEM VALUE";
        }
    }
    if names.is_empty() {
        return Ok(());
    }
    let full = format!("{}.{}", qi(schema), qi(table.1));
    let literals: Vec<String> = names.iter().map(|c| format!("format('%L', {c})")).collect();
    let mut inserts = Inserts::new(format!(
        "INSERT INTO {full} ({}){overriding} VALUES ",
        names.join(", ")
    ));
    let sql = format!("SELECT {} FROM ONLY {full}", literals.join(", "));
    let mut stream = sqlx::raw_sql(AssertSqlSafe(sql)).fetch(pool);
    while let Some(row) = stream.next().await {
        let row = row?;
        let values: Vec<String> = (0..names.len())
            .map(|i| row.try_get_unchecked(i))
            .collect::<Result<_, _>>()?;
        inserts.row(&values, out)?;
    }
    inserts.flush(out)
}

/// `setval` for every sequence the script creates, directly or as an identity.
async fn sequence_values(
    pool: &PgPool,
    schema: i64,
    req: &ExportRequest,
    tables: &HashSet<i64>,
    out: &mut Output,
) -> AppResult<()> {
    let sql = "SELECT c.oid::int8, format('%I.%I', n.nspname, c.relname), coalesce(d.refobjid::int8, 0), \
         CASE WHEN d.deptype = 'i' THEN format('pg_catalog.pg_get_serial_sequence(%L, %L)', format('%I.%I', tn.nspname, t.relname), a.attname) \
              ELSE quote_literal(format('%I.%I', n.nspname, c.relname)) END, coalesce(d.deptype = 'i', false) \
         FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         LEFT JOIN pg_depend d ON d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'i' \
         LEFT JOIN pg_class t ON t.oid = d.refobjid LEFT JOIN pg_namespace tn ON tn.oid = t.relnamespace \
         LEFT JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid \
         WHERE n.oid = $1::oid AND c.relkind = 'S' ORDER BY c.relname";
    for r in query(pool, sql, schema).await? {
        let (name, table, target, identity): (String, i64, String, bool) =
            (get(&r, 1)?, get(&r, 2)?, get(&r, 3)?, get(&r, 4)?);
        let wanted = if identity {
            tables.contains(&table)
        } else {
            req.wants(ObjectKind::Sequences)
        };
        if !wanted {
            continue;
        }
        let at = sqlx::raw_sql(AssertSqlSafe(format!(
            "SELECT last_value::text, is_called::text FROM {name}"
        )))
        .fetch_one(pool)
        .await?;
        let (value, called): (String, String) =
            (at.try_get_unchecked(0)?, at.try_get_unchecked(1)?);
        out.write(&format!(
            "SELECT pg_catalog.setval({target}, {value}, {called});\n"
        ))?;
    }
    Ok(())
}

/// Comments, owners and privileges of what is not a table or view.
const COMMENTS: &str = "SELECT o.oid::int8, format('COMMENT ON %s %s IS %L;', CASE o.prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, o.oid::regprocedure, d.description) \
     FROM pg_proc o JOIN pg_description d ON d.objoid = o.oid AND d.classoid = 'pg_proc'::regclass WHERE o.pronamespace = $1::oid AND o.prokind <> 'a' \
     UNION ALL SELECT o.oid::int8, format('COMMENT ON %s %s IS %L;', CASE o.typtype WHEN 'd' THEN 'DOMAIN' ELSE 'TYPE' END, o.oid::regtype, d.description) \
     FROM pg_type o JOIN pg_description d ON d.objoid = o.oid AND d.classoid = 'pg_type'::regclass WHERE o.typnamespace = $1::oid \
     UNION ALL SELECT o.oid::int8, format('COMMENT ON %s %s IS %L;', CASE o.relkind WHEN 'S' THEN 'SEQUENCE' ELSE 'MATERIALIZED VIEW' END, o.oid::regclass, d.description) \
     FROM pg_class o JOIN pg_description d ON d.objoid = o.oid AND d.classoid = 'pg_class'::regclass AND d.objsubid = 0 WHERE o.relnamespace = $1::oid AND o.relkind IN ('S', 'm') \
     UNION ALL SELECT i.indrelid::int8, format('COMMENT ON INDEX %s IS %L;', o.oid::regclass, d.description) \
     FROM pg_index i JOIN pg_class o ON o.oid = i.indexrelid JOIN pg_description d ON d.objoid = o.oid AND d.classoid = 'pg_class'::regclass AND d.objsubid = 0 WHERE o.relnamespace = $1::oid \
     UNION ALL SELECT coalesce(nullif(k.conrelid, 0), k.contypid)::int8, format('COMMENT ON CONSTRAINT %I ON %s %s IS %L;', k.conname, \
         CASE WHEN k.conrelid = 0 THEN 'DOMAIN' ELSE '' END, \
         CASE WHEN k.conrelid = 0 THEN k.contypid::regtype::text ELSE k.conrelid::regclass::text END, d.description) \
     FROM pg_constraint k JOIN pg_description d ON d.objoid = k.oid AND d.classoid = 'pg_constraint'::regclass \
     WHERE k.connamespace = $1::oid AND k.contype <> 'f' \
     UNION ALL SELECT n.oid::int8, format('COMMENT ON SCHEMA %I IS %L;', n.nspname, d.description) \
     FROM pg_namespace n JOIN pg_description d ON d.objoid = n.oid AND d.classoid = 'pg_namespace'::regclass \
     WHERE n.oid = $1::oid AND d.description <> 'standard public schema'";

/// Grants on single columns, which neither a table's grants nor `ACCESS` hold.
const COLUMN_ACCESS: &str = "SELECT c.oid::int8, format('GRANT %s (%I) ON TABLE %s TO %s%s;', x.privilege_type, a.attname, c.oid::regclass, \
         CASE WHEN x.grantee = 0 THEN 'PUBLIC' ELSE quote_ident(pg_get_userbyid(x.grantee)) END, \
         CASE WHEN x.is_grantable THEN ' WITH GRANT OPTION' ELSE '' END) \
     FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid CROSS JOIN LATERAL aclexplode(a.attacl) x \
     WHERE c.relnamespace = $1::oid AND a.attnum > 0 AND NOT a.attisdropped AND x.grantee <> c.relowner \
     ORDER BY c.relname, a.attnum, x.privilege_type, x.grantee";

const ACCESS: &str = "WITH o(oid, kind, name, owner, acl) AS ( \
     SELECT oid, CASE prokind WHEN 'p' THEN 'PROCEDURE' ELSE 'FUNCTION' END, oid::regprocedure::text, proowner, proacl FROM pg_proc WHERE pronamespace = $1::oid AND prokind <> 'a' \
     UNION ALL SELECT t.oid, CASE t.typtype WHEN 'd' THEN 'DOMAIN' ELSE 'TYPE' END, t.oid::regtype::text, t.typowner, t.typacl FROM pg_type t LEFT JOIN pg_class c ON c.oid = t.typrelid \
         WHERE t.typnamespace = $1::oid AND (t.typtype IN ('e', 'd', 'r') OR c.relkind = 'c') \
     UNION ALL SELECT oid, 'SEQUENCE', oid::regclass::text, relowner, relacl FROM pg_class WHERE relnamespace = $1::oid AND relkind = 'S' \
     UNION ALL SELECT oid, 'SCHEMA', quote_ident(nspname), nspowner, nspacl FROM pg_namespace WHERE oid = $1::oid ) \
     SELECT o.oid::int8, format('ALTER %s %s OWNER TO %I;', o.kind, o.name, pg_get_userbyid(o.owner)) \
         || CASE WHEN o.acl IS NULL THEN '' ELSE \
             CASE WHEN o.kind IN ('FUNCTION', 'PROCEDURE', 'TYPE', 'DOMAIN') THEN format(E'\\nREVOKE ALL ON %s %s FROM PUBLIC;', CASE o.kind WHEN 'DOMAIN' THEN 'DOMAIN' ELSE o.kind END, o.name) ELSE '' END \
             || coalesce((SELECT string_agg(format(E'\\nGRANT %s ON %s %s TO %s%s;', a.privilege_type, o.kind, o.name, \
                    CASE WHEN a.grantee = 0 THEN 'PUBLIC' ELSE quote_ident(pg_get_userbyid(a.grantee)) END, \
                    CASE WHEN a.is_grantable THEN ' WITH GRANT OPTION' ELSE '' END), '') \
                 FROM aclexplode(o.acl) a WHERE a.grantee <> o.owner), '') END \
     FROM o ORDER BY o.kind <> 'SCHEMA', o.name";

/// Whether `psql` would read part of `sql` as its own command: a backslash
/// outside quotes and comments. It is read as `psql` reads it, and anything
/// left open or unclear counts too.
pub fn psql_would_obey(sql: &str) -> bool {
    // Every non-ASCII character can be part of a name.
    let starts = |c: char| c.is_ascii_alphabetic() || c == '_' || !c.is_ascii();
    let continues = |c: char| starts(c) || c.is_ascii_digit();
    let length_while =
        |s: &str, keep: &dyn Fn(char) -> bool| s.find(|c| !keep(c)).unwrap_or(s.len());
    let mut i = 0;
    while let Some(c) = sql[i..].chars().next() {
        let rest = &sql[i..];
        let length = match c {
            '\\' => return true,
            '\'' | '"' => match quoted(rest, c, false) {
                Some(n) => n,
                None => return true,
            },
            // A whole name, so a `$` inside it opens nothing. Only `E'…'` has
            // backslash escapes.
            c if starts(c) => {
                let n = length_while(rest, &|c| continues(c) || c == '$');
                if rest[..n].eq_ignore_ascii_case("e") && rest[n..].starts_with('\'') {
                    match quoted(&rest[n..], '\'', true) {
                        Some(m) => n + m,
                        None => return true,
                    }
                } else {
                    n
                }
            }
            c if c.is_ascii_digit() => {
                let mut n = length_while(rest, &|c| c.is_ascii_digit() || c == '.');
                let exponent = rest[n..]
                    .strip_prefix(['e', 'E'])
                    .map(|e| e.strip_prefix(['+', '-']).unwrap_or(e));
                if let Some(digits) =
                    exponent.filter(|e| e.starts_with(|c: char| c.is_ascii_digit()))
                {
                    n = rest.len() - digits.len() + length_while(digits, &|c| c.is_ascii_digit());
                }
                // What a number runs into is read differently by each version.
                if rest[n..].starts_with(|c: char| starts(c) || c == '$') {
                    return true;
                }
                n
            }
            '-' if rest.starts_with("--") => rest.find(['\n', '\r']).unwrap_or(rest.len()),
            '/' if rest.starts_with("/*") => {
                let mut depth = 0;
                let mut at = 0;
                loop {
                    if rest[at..].starts_with("/*") {
                        depth += 1;
                        at += 2;
                    } else if rest[at..].starts_with("*/") {
                        depth -= 1;
                        at += 2;
                        if depth == 0 {
                            break at;
                        }
                    } else if let Some(c) = rest[at..].chars().next() {
                        at += c.len_utf8();
                    } else {
                        return true;
                    }
                }
            }
            // `$1` is a parameter; `$tag$ … $tag$` a string.
            '$' if rest[1..].starts_with(|c: char| c.is_ascii_digit()) => {
                let n = 1 + length_while(&rest[1..], &|c| c.is_ascii_digit());
                if rest[n..].starts_with(starts) {
                    return true;
                }
                n
            }
            '$' => {
                let n = length_while(&rest[1..], &continues);
                if rest[1 + n..].starts_with('$') {
                    let tag = &rest[..n + 2];
                    match rest[tag.len()..].find(tag) {
                        Some(end) => end + 2 * tag.len(),
                        None => return true,
                    }
                } else {
                    1
                }
            }
            _ => c.len_utf8(),
        };
        i += length;
    }
    false
}

/// The length of the string or quoted name at the start of `s`, or `None` if it
/// never closes or is carried on unclearly. A doubled quote carries it on.
fn quoted(s: &str, quote: char, escapes: bool) -> Option<usize> {
    let mut chars = s.char_indices().skip(1).peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' && escapes {
            chars.next();
        } else if c == quote {
            if chars.next_if(|&(_, n)| n == quote).is_some() {
                continue;
            }
            let mut after = &s[i + 1..];
            let mut line = false;
            loop {
                let trimmed = after.trim_start_matches([' ', '\t', '\n', '\r', '\x0c', '\x0b']);
                line |= after[..after.len() - trimmed.len()].contains(['\n', '\r']);
                after = trimmed;
                if !after.starts_with("--") {
                    break;
                }
                after = &after[after.find(['\n', '\r']).unwrap_or(after.len())..];
            }
            // Whether a carried `E'…'` keeps its escapes is not agreed on.
            if escapes && line && after.starts_with('\'') {
                return None;
            }
            return Some(i + 1);
        }
    }
    None
}

/// Write definitions the server worded, which must hold nothing for `psql`.
fn define(out: &mut Output, name: &str, sql: &str) -> AppResult<()> {
    if psql_would_obey(sql) {
        return Err(AppError::Invalid(format!(
            "{name} holds text psql would run as its own command (a backslash outside quotes), so it was not exported. Change it, or untick its kind."
        )));
    }
    out.write(sql)
}

/// Functions that run with their owner's rights: `(oid, signature)`.
async fn definer_routines(pool: &PgPool, schema: i64) -> AppResult<Vec<(i64, String)>> {
    pairs(
        pool,
        "SELECT o.oid::int8, o.oid::regprocedure::text FROM pg_proc o WHERE o.pronamespace = $1::oid AND o.prosecdef ORDER BY 2",
        schema,
    )
    .await
}

async fn write(pool: &PgPool, req: &ExportRequest, out: &mut Output) -> AppResult<()> {
    let schema = req.schema.as_str();
    let oid = schema_oid(pool, schema).await?;
    let needs = dependencies(pool, oid).await?;
    let relations = relations(pool, oid).await?;
    let wanted = |r: &Relation| match r.kind.as_str() {
        "r" => req.wants(ObjectKind::Tables),
        "v" => req.wants(ObjectKind::Views),
        _ => req.wants(ObjectKind::MaterializedViews),
    };
    let chosen: HashSet<i64> = relations
        .iter()
        .filter(|r| wanted(r))
        .map(|r| r.oid)
        .collect();
    let tables: HashSet<i64> = relations
        .iter()
        .filter(|r| r.kind == "r" && wanted(r))
        .map(|r| r.oid)
        .collect();
    let mut table_data: Vec<(i64, String)> = relations
        .iter()
        .filter(|r| tables.contains(&r.oid))
        .map(|r| (r.oid, r.name.clone()))
        .collect();

    out.write(
        "-- RecordPro schema export (PostgreSQL, built in). Load with psql or any client.\n",
    )?;
    for what in unsupported_on(pool, schema).await? {
        out.write(&format!(
            "-- Not included: {}\n",
            what.replace(['\r', '\n'], " ")
        ))?;
    }
    if !req.structure() {
        if by_foreign_keys(pool, oid, &mut table_data).await? {
            out.write("-- Warning: some foreign keys form a loop, so loading may be refused.\n")?;
        }
        out.write("-- Data only: triggers already in the target run as rows are added.\n")?;
    }
    out.write("\nSET client_encoding = 'UTF8';\nSET standard_conforming_strings = on;\nSET check_function_bodies = off;\n\n")?;

    let mut foreign_keys = String::new();
    let mut indexes = String::new();
    let mut extras = String::new();
    if req.structure() {
        out.write(&format!("CREATE SCHEMA IF NOT EXISTS {};\n", qi(schema)))?;
        let mut objects = Vec::new();
        if req.wants(ObjectKind::Types) {
            objects.extend(
                types(pool, oid)
                    .await?
                    .into_iter()
                    .map(|(o, name, sql)| Object {
                        key: ('t', o),
                        name,
                        sql,
                    }),
            );
        }
        if req.wants(ObjectKind::Sequences) {
            objects.extend(
                sequences(pool, oid)
                    .await?
                    .into_iter()
                    .map(|(o, name, sql)| Object {
                        key: ('r', o),
                        name,
                        sql,
                    }),
            );
        }
        if req.wants(ObjectKind::Functions) {
            // Loaded without its owner, such a function would run as whoever loads it.
            let definers: HashMap<i64, String> = if req.wants(ObjectKind::Grants) {
                HashMap::new()
            } else {
                definer_routines(pool, oid).await?.into_iter().collect()
            };
            objects.extend(
                functions(pool, oid)
                    .await?
                    .into_iter()
                    .map(|(o, name, mut sql)| {
                        if let Some(signature) = definers.get(&o) {
                            sql.push_str(&format!("\nALTER ROUTINE {signature} SECURITY INVOKER;"));
                        }
                        Object {
                            key: ('p', o),
                            name,
                            sql,
                        }
                    }),
            );
        }
        let options = DdlOptions {
            fk_last: true,
            keep_sequences: true,
            no_data: true,
            grants: req.wants(ObjectKind::Grants),
            ..DdlOptions::default()
        };
        for r in relations.iter().filter(|r| wanted(r)) {
            out.check_cancelled()?;
            let parts = table_ddl_parts(pool, schema, &r.name, options).await?;
            indexes.push_str(&parts.indexes);
            // A table's comments and grants wait for the end; a view's come with it.
            extras.push_str(&parts.rest);
            objects.push(Object {
                key: ('r', r.oid),
                name: r.name.clone(),
                sql: parts.create,
            });
        }
        for object in in_order(objects, &needs) {
            out.object(&object.name);
            define(out, &object.name, &format!("\n{}\n", object.sql.trim_end()))?;
        }
    }

    if req.data() {
        out.write("\n")?;
        // Written in dependency order so a partly loaded script is easier to follow.
        for (table, name) in &table_data {
            out.object(name);
            rows_of(pool, schema, (*table, name), out).await?;
        }
        sequence_values(pool, oid, req, &tables, out).await?;
    }

    if req.structure() {
        let owned = "SELECT c.oid::int8, d.refobjid::int8, format('ALTER SEQUENCE %I.%I OWNED BY %I.%I.%I;', n.nspname, c.relname, n.nspname, t.relname, a.attname) \
             FROM pg_depend d JOIN pg_class c ON c.oid = d.objid JOIN pg_class t ON t.oid = d.refobjid JOIN pg_namespace n ON n.oid = c.relnamespace \
             JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid \
             WHERE d.classid = 'pg_class'::regclass AND d.deptype = 'a' AND c.relkind = 'S' AND c.relnamespace = $1::oid AND t.relnamespace = $1::oid ORDER BY c.relname";
        if req.wants(ObjectKind::Sequences) {
            for r in query(pool, owned, oid).await? {
                if tables.contains(&get(&r, 1)?) {
                    define(out, "A sequence", &format!("{}\n", get::<String>(&r, 2)?))?;
                }
            }
        }
        define(out, "An index", &indexes)?;
        let matview_indexes = "SELECT i.indrelid::int8, pg_get_indexdef(i.indexrelid) || ';' FROM pg_index i JOIN pg_class c ON c.oid = i.indrelid \
             WHERE c.relnamespace = $1::oid AND c.relkind = 'm' ORDER BY i.indexrelid";
        for (of, sql) in pairs(pool, matview_indexes, oid).await? {
            if chosen.contains(&of) {
                define(out, "A materialized view index", &format!("{sql}\n"))?;
            }
        }
        let keys = "SELECT conrelid::int8, confrelid::int8, format('ALTER TABLE ONLY %I.%I ADD CONSTRAINT %I %s;', n.nspname, c.relname, k.conname, pg_get_constraintdef(k.oid)) \
             || CASE WHEN obj_description(k.oid, 'pg_constraint') IS NULL THEN '' \
                 ELSE format(E'\\nCOMMENT ON CONSTRAINT %I ON %I.%I IS %L;', k.conname, n.nspname, c.relname, obj_description(k.oid, 'pg_constraint')) END \
             FROM pg_constraint k JOIN pg_class c ON c.oid = k.conrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
             WHERE k.contype = 'f' AND k.connamespace = $1::oid ORDER BY c.relname, k.conname";
        for r in query(pool, keys, oid).await? {
            // A key to a table that is not in the script would stop the load.
            if tables.contains(&get(&r, 0)?) && tables.contains(&get(&r, 1)?) {
                foreign_keys.push_str(&format!("{}\n", get::<String>(&r, 2)?));
            }
        }
        define(out, "A foreign key", &foreign_keys)?;
    }

    // Filled after the rows are in, each after the ones it reads.
    if req.data() || req.structure() {
        let views: Vec<Object> = relations
            .iter()
            .filter(|r| r.kind == "m" && chosen.contains(&r.oid))
            .map(|r| Object {
                key: ('r', r.oid),
                name: r.name.clone(),
                sql: format!("REFRESH MATERIALIZED VIEW {}.{};", qi(schema), qi(&r.name)),
            })
            .collect();
        if req.data() {
            for view in in_order(views, &needs) {
                out.write(&format!("{}\n", view.sql))?;
            }
        }
    }

    if req.structure() {
        if req.wants(ObjectKind::Triggers) {
            let triggers = "SELECT c.oid::int8, pg_get_triggerdef(t.oid) || ';' || CASE WHEN t.tgenabled = 'D' \
                     THEN format(E'\\nALTER TABLE %I.%I DISABLE TRIGGER %I;', n.nspname, c.relname, t.tgname) ELSE '' END \
                 || CASE WHEN obj_description(t.oid, 'pg_trigger') IS NULL THEN '' \
                     ELSE format(E'\\nCOMMENT ON TRIGGER %I ON %I.%I IS %L;', t.tgname, n.nspname, c.relname, obj_description(t.oid, 'pg_trigger')) END \
                 FROM pg_trigger t JOIN pg_class c ON c.oid = t.tgrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
                 WHERE n.oid = $1::oid AND NOT t.tgisinternal ORDER BY c.relname, t.tgname";
            for (of, sql) in pairs(pool, triggers, oid).await? {
                if chosen.contains(&of) {
                    define(out, "A trigger, comment or grant", &format!("{sql}\n"))?;
                }
            }
        }
        define(out, "A table comment or grant", &extras)?;
        // Only of objects the script made.
        let mut made: HashSet<i64> = chosen.clone();
        made.insert(oid);
        if req.wants(ObjectKind::Types) {
            made.extend(types(pool, oid).await?.iter().map(|t| t.0));
        }
        if req.wants(ObjectKind::Functions) {
            made.extend(functions(pool, oid).await?.iter().map(|f| f.0));
        }
        if req.wants(ObjectKind::Sequences) {
            made.extend(sequences(pool, oid).await?.iter().map(|s| s.0));
        }
        for (of, sql) in pairs(pool, COMMENTS, oid).await? {
            if made.contains(&of) {
                define(out, "A trigger, comment or grant", &format!("{sql}\n"))?;
            }
        }
        if req.wants(ObjectKind::Grants) {
            for (of, sql) in pairs(pool, COLUMN_ACCESS, oid).await? {
                if chosen.contains(&of) {
                    define(out, "A trigger, comment or grant", &format!("{sql}\n"))?;
                }
            }
            for (of, sql) in pairs(pool, ACCESS, oid).await? {
                // Tables and views wrote their own.
                if made.contains(&of) && !chosen.contains(&of) {
                    define(out, "A trigger, comment or grant", &format!("{sql}\n"))?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/postgres.rs"]
pub(crate) mod tests;
