use sqlx::postgres::PgPool;
use sqlx::postgres::types::Oid;
use sqlx::{AssertSqlSafe, Row};

use super::plan;
use super::{
    CheckConstraint, ColumnDetail, DdlOptions, ForeignKey, IndexDetail, Plan, TableDetail,
    TableStats,
};
use crate::db::TableKind;
use crate::db::drivers::postgres::quote_ident;
use crate::error::{AppError, AppResult};

/// Words that must stay quoted when used as names.
const RESERVED: &[&str] = &[
    "all",
    "analyse",
    "analyze",
    "and",
    "any",
    "array",
    "as",
    "asc",
    "both",
    "case",
    "cast",
    "check",
    "collate",
    "column",
    "constraint",
    "create",
    "current_date",
    "current_time",
    "current_timestamp",
    "current_user",
    "default",
    "desc",
    "distinct",
    "do",
    "else",
    "end",
    "except",
    "false",
    "fetch",
    "for",
    "foreign",
    "from",
    "grant",
    "group",
    "having",
    "in",
    "initially",
    "intersect",
    "into",
    "lateral",
    "leading",
    "limit",
    "localtime",
    "localtimestamp",
    "not",
    "null",
    "offset",
    "on",
    "only",
    "or",
    "order",
    "placing",
    "primary",
    "references",
    "returning",
    "select",
    "session_user",
    "some",
    "symmetric",
    "table",
    "then",
    "to",
    "trailing",
    "true",
    "union",
    "unique",
    "user",
    "using",
    "variadic",
    "when",
    "where",
    "window",
    "with",
];

/// Quote a name only when it needs it, as pg_dump does, so DDL reads cleanly.
pub fn qi(name: &str) -> String {
    let plain = !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '$');
    if plain && !RESERVED.contains(&name) {
        name.to_string()
    } else {
        quote_ident(name)
    }
}

struct Rel {
    oid: Oid,
    kind: TableKind,
    relkind: String,
}

async fn find(pool: &PgPool, schema: &str, table: &str) -> AppResult<Rel> {
    let row = sqlx::query(
        "SELECT c.oid, c.relkind::text FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace \
         WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p', 'v', 'm', 'f')",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::UnknownTable(format!("{schema}.{table}")))?;
    let relkind: String = row.try_get(1)?;
    Ok(Rel {
        oid: row.try_get(0)?,
        kind: if matches!(relkind.as_str(), "v" | "m") {
            TableKind::View
        } else {
            TableKind::Table
        },
        relkind,
    })
}

fn action(code: &str) -> String {
    match code {
        "r" => "RESTRICT",
        "c" => "CASCADE",
        "n" => "SET NULL",
        "d" => "SET DEFAULT",
        _ => "NO ACTION",
    }
    .into()
}

const FK_SELECT: &str = "SELECT con.conname::text, ns.nspname::text, cl.relname::text, \
    (SELECT array_agg(att.attname::text ORDER BY k.ord) FROM unnest(con.conkey) WITH ORDINALITY k(attnum, ord) \
       JOIN pg_attribute att ON att.attrelid = con.conrelid AND att.attnum = k.attnum), \
    rns.nspname::text, rcl.relname::text, \
    (SELECT array_agg(att.attname::text ORDER BY k.ord) FROM unnest(con.confkey) WITH ORDINALITY k(attnum, ord) \
       JOIN pg_attribute att ON att.attrelid = con.confrelid AND att.attnum = k.attnum), \
    con.confdeltype::text, con.confupdtype::text \
    FROM pg_constraint con \
    JOIN pg_class cl ON cl.oid = con.conrelid JOIN pg_namespace ns ON ns.oid = cl.relnamespace \
    JOIN pg_class rcl ON rcl.oid = con.confrelid JOIN pg_namespace rns ON rns.oid = rcl.relnamespace \
    WHERE con.contype = 'f' AND ";

fn fk_from(r: &sqlx::postgres::PgRow) -> AppResult<ForeignKey> {
    Ok(ForeignKey {
        name: r.try_get(0)?,
        from_schema: r.try_get(1)?,
        from_table: r.try_get(2)?,
        from_columns: r.try_get::<Option<Vec<String>>, _>(3)?.unwrap_or_default(),
        to_schema: r.try_get(4)?,
        to_table: r.try_get(5)?,
        to_columns: r.try_get::<Option<Vec<String>>, _>(6)?.unwrap_or_default(),
        on_delete: action(&r.try_get::<String, _>(7)?),
        on_update: action(&r.try_get::<String, _>(8)?),
    })
}

pub async fn table_detail(pool: &PgPool, schema: &str, table: &str) -> AppResult<TableDetail> {
    let rel = find(pool, schema, table).await?;

    let cols = sqlx::query(
        "SELECT a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull, pg_get_expr(d.adbin, d.adrelid), \
                a.attidentity::text, a.attgenerated::text, col_description(a.attrelid, a.attnum) \
         FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;

    let idx_rows = sqlx::query(
        "SELECT ic.relname::text, i.indisunique, i.indisprimary, am.amname::text, pg_relation_size(ic.oid)::bigint, \
                (SELECT array_agg(pg_get_indexdef(i.indexrelid, k, true) ORDER BY k) FROM generate_series(1, i.indnkeyatts::int) k) \
         FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid JOIN pg_am am ON am.oid = ic.relam \
         WHERE i.indrelid = $1 ORDER BY ic.relname",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;
    let mut indexes = Vec::new();
    for r in &idx_rows {
        indexes.push(IndexDetail {
            name: r.try_get(0)?,
            unique: r.try_get(1)?,
            primary: r.try_get(2)?,
            method: r.try_get(3)?,
            size_bytes: r.try_get(4)?,
            columns: r.try_get::<Option<Vec<String>>, _>(5)?.unwrap_or_default(),
        });
    }

    let foreign_keys: Vec<ForeignKey> = sqlx::query(AssertSqlSafe(format!(
        "{FK_SELECT}con.conrelid = $1 ORDER BY con.conname"
    )))
    .bind(rel.oid)
    .fetch_all(pool)
    .await?
    .iter()
    .map(fk_from)
    .collect::<AppResult<_>>()?;
    let referenced_by: Vec<ForeignKey> = sqlx::query(AssertSqlSafe(format!(
        "{FK_SELECT}con.confrelid = $1 ORDER BY con.conname"
    )))
    .bind(rel.oid)
    .fetch_all(pool)
    .await?
    .iter()
    .map(fk_from)
    .collect::<AppResult<_>>()?;

    let check_rows = sqlx::query(
        "SELECT con.conname::text, pg_get_constraintdef(con.oid, true), \
                (SELECT array_agg(att.attname::text) FROM unnest(con.conkey) k(attnum) \
                   JOIN pg_attribute att ON att.attrelid = con.conrelid AND att.attnum = k.attnum) \
         FROM pg_constraint con WHERE con.conrelid = $1 AND con.contype = 'c' ORDER BY con.conname",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;
    let mut checks = Vec::new();
    let mut checked_columns: Vec<String> = Vec::new();
    for r in &check_rows {
        checks.push(CheckConstraint {
            name: r.try_get(0)?,
            definition: r.try_get(1)?,
        });
        checked_columns.extend(r.try_get::<Option<Vec<String>>, _>(2)?.unwrap_or_default());
    }

    let mut columns = Vec::new();
    for r in &cols {
        let name: String = r.try_get(0)?;
        let identity: String = r.try_get(4)?;
        let generated: String = r.try_get(5)?;
        let mut keys = Vec::new();
        if indexes
            .iter()
            .any(|i| i.primary && i.columns.contains(&name))
        {
            keys.push("PK".to_string());
        }
        if foreign_keys.iter().any(|f| f.from_columns.contains(&name)) {
            keys.push("FK".into());
        }
        if indexes
            .iter()
            .any(|i| !i.primary && i.unique && i.columns == [name.clone()])
        {
            keys.push("UQ".into());
        } else if indexes
            .iter()
            .any(|i| !i.primary && !i.unique && i.columns.contains(&name))
        {
            keys.push("IDX".into());
        }
        if checked_columns.contains(&name) {
            keys.push("CHECK".into());
        }
        columns.push(ColumnDetail {
            data_type: r.try_get(1)?,
            not_null: r.try_get(2)?,
            default: if identity.is_empty() && generated.is_empty() {
                r.try_get(3)?
            } else {
                None
            },
            generated: match (identity.as_str(), generated.as_str()) {
                ("a" | "d", _) => Some("identity".into()),
                (_, "s") => Some("generated".into()),
                _ => None,
            },
            keys,
            comment: r.try_get(6)?,
            name,
        });
    }

    let st = sqlx::query(
        "SELECT c.reltuples::bigint, pg_total_relation_size(c.oid)::bigint, pg_get_userbyid(c.relowner)::text, obj_description(c.oid, 'pg_class'), \
                (SELECT to_char(greatest(s.last_analyze, s.last_autoanalyze) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
                   FROM pg_stat_all_tables s WHERE s.relid = c.oid) \
         FROM pg_class c WHERE c.oid = $1",
    )
    .bind(rel.oid)
    .fetch_one(pool)
    .await?;
    let reltuples: i64 = st.try_get(0)?;

    Ok(TableDetail {
        schema: schema.into(),
        name: table.into(),
        kind: rel.kind,
        columns,
        indexes,
        foreign_keys,
        referenced_by,
        checks,
        stats: TableStats {
            // -1 means "never analysed", which is not a row count.
            rows_estimate: (reltuples >= 0).then_some(reltuples),
            total_bytes: st.try_get(1)?,
            owner: st.try_get(2)?,
            comment: st.try_get(3)?,
            last_analyzed: st.try_get(4)?,
        },
    })
}

/// pg_dump-style DDL from the catalog, which PostgreSQL has no single call for.
pub async fn table_ddl(
    pool: &PgPool,
    schema: &str,
    table: &str,
    options: DdlOptions,
) -> AppResult<String> {
    let rel = find(pool, schema, table).await?;
    let name = if options.qualify {
        format!("{}.{}", qi(schema), qi(table))
    } else {
        qi(table)
    };

    if rel.kind == TableKind::View {
        let def: String = sqlx::query("SELECT pg_get_viewdef($1, true)")
            .bind(rel.oid)
            .fetch_one(pool)
            .await?
            .try_get(0)?;
        let what = if rel.relkind == "m" {
            "MATERIALIZED VIEW"
        } else {
            "VIEW"
        };
        let mut out = format!(
            "CREATE {what} {name} AS\n{};\n",
            def.trim().trim_end_matches(';')
        );
        if options.comments {
            comments(pool, &rel, &name, &mut out).await?;
        }
        return Ok(out);
    }

    let detail = table_detail(pool, schema, table).await?;
    let mut lines: Vec<String> = Vec::new();
    for c in &detail.columns {
        let (data_type, default) = serial_form(&c.data_type, &c.default);
        let mut l = format!("    {} {}", qi(&c.name), data_type);
        match c.generated.as_deref() {
            Some("identity") => {
                let always: String = sqlx::query("SELECT attidentity::text FROM pg_attribute WHERE attrelid = $1 AND attname = $2")
                    .bind(rel.oid)
                    .bind(&c.name)
                    .fetch_one(pool)
                    .await?
                    .try_get(0)?;
                l.push_str(if always == "a" {
                    " GENERATED ALWAYS AS IDENTITY"
                } else {
                    " GENERATED BY DEFAULT AS IDENTITY"
                });
            }
            Some(_) => {
                let expr: Option<String> = sqlx::query(
                    "SELECT pg_get_expr(d.adbin, d.adrelid) FROM pg_attrdef d JOIN pg_attribute a ON a.attrelid = d.adrelid AND a.attnum = d.adnum \
                     WHERE d.adrelid = $1 AND a.attname = $2",
                )
                .bind(rel.oid)
                .bind(&c.name)
                .fetch_optional(pool)
                .await?
                .map(|r| r.try_get(0))
                .transpose()?;
                l.push_str(&format!(
                    " GENERATED ALWAYS AS ({}) STORED",
                    expr.unwrap_or_default()
                ));
            }
            None => {}
        }
        if c.not_null {
            l.push_str(" NOT NULL");
        }
        if let Some(d) = &default {
            l.push_str(&format!(" DEFAULT {d}"));
        }
        lines.push(l);
    }
    // Primary key, unique, foreign key, then check: the order pg_dump uses.
    let cons = sqlx::query(
        "SELECT conname::text, pg_get_constraintdef(oid, true) FROM pg_constraint WHERE conrelid = $1 AND contype IN ('p', 'u', 'f', 'c') \
         ORDER BY CASE contype WHEN 'p' THEN 1 WHEN 'u' THEN 2 WHEN 'f' THEN 3 ELSE 4 END, conname",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;
    for r in &cons {
        let (n, def): (String, String) = (r.try_get(0)?, r.try_get(1)?);
        lines.push(format!("    CONSTRAINT {} {def}", qi(&n)));
    }
    let mut out = format!("CREATE TABLE {name} (\n{}\n);\n", lines.join(",\n"));

    if options.indexes {
        let rows = sqlx::query(
            "SELECT pg_get_indexdef(i.indexrelid) FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid \
             WHERE i.indrelid = $1 AND NOT EXISTS (SELECT 1 FROM pg_constraint c WHERE c.conindid = i.indexrelid AND c.conrelid = i.indrelid) \
             ORDER BY ic.relname",
        )
        .bind(rel.oid)
        .fetch_all(pool)
        .await?;
        if !rows.is_empty() {
            out.push('\n');
        }
        for r in rows {
            let mut def: String = r.try_get(0)?;
            if !options.qualify {
                def = def.replacen(
                    &format!(" ON {}.{} ", qi(schema), qi(table)),
                    &format!(" ON {} ", qi(table)),
                    1,
                );
            }
            out.push_str(&def);
            out.push_str(";\n");
        }
    }
    if options.comments {
        comments(pool, &rel, &name, &mut out).await?;
    }
    Ok(out)
}

/// A column filled from its own sequence is written as `serial`/`bigserial`:
/// its default names a sequence that would not exist when the DDL is replayed.
fn serial_form(data_type: &str, default: &Option<String>) -> (String, Option<String>) {
    let from_sequence = default
        .as_deref()
        .is_some_and(|d| d.starts_with("nextval(") && d.ends_with("::regclass)"));
    match (from_sequence, data_type) {
        (true, "bigint") => ("bigserial".into(), None),
        (true, "integer") => ("serial".into(), None),
        (true, "smallint") => ("smallserial".into(), None),
        _ => (data_type.to_string(), default.clone()),
    }
}

fn literal(s: &str) -> String {
    crate::db::quote::literal(crate::connection::config::Driver::Postgres, s)
}

async fn comments(pool: &PgPool, rel: &Rel, name: &str, out: &mut String) -> AppResult<()> {
    let table_comment: Option<String> = sqlx::query("SELECT obj_description($1, 'pg_class')")
        .bind(rel.oid)
        .fetch_one(pool)
        .await?
        .try_get(0)?;
    let cols = sqlx::query(
        "SELECT attname::text, col_description(attrelid, attnum) FROM pg_attribute WHERE attrelid = $1 AND attnum > 0 AND NOT attisdropped \
         AND col_description(attrelid, attnum) IS NOT NULL ORDER BY attnum",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;
    if table_comment.is_none() && cols.is_empty() {
        return Ok(());
    }
    out.push('\n');
    if let Some(c) = table_comment {
        out.push_str(&format!(
            "COMMENT ON {} {name} IS {};\n",
            if rel.kind == TableKind::View {
                "VIEW"
            } else {
                "TABLE"
            },
            literal(&c)
        ));
    }
    for r in cols {
        let (col, c): (String, String) = (r.try_get(0)?, r.try_get(1)?);
        out.push_str(&format!(
            "COMMENT ON COLUMN {name}.{} IS {};\n",
            qi(&col),
            literal(&c)
        ));
    }
    Ok(())
}

pub async fn relations(pool: &PgPool, schema: &str) -> AppResult<Vec<ForeignKey>> {
    sqlx::query(AssertSqlSafe(format!(
        "{FK_SELECT}ns.nspname = $1 ORDER BY cl.relname, con.conname"
    )))
    .bind(schema)
    .fetch_all(pool)
    .await?
    .iter()
    .map(fk_from)
    .collect()
}

/// Plans inside a READ ONLY transaction that is always rolled back, so even a
/// function with side effects called by a SELECT cannot change anything.
pub async fn explain(pool: &PgPool, sql: &str, analyze: bool) -> AppResult<Plan> {
    let mut conn = pool.acquire().await?;
    sqlx::raw_sql("BEGIN READ ONLY").execute(&mut *conn).await?;
    let options = if analyze {
        "(ANALYZE, BUFFERS, FORMAT JSON)"
    } else {
        "(FORMAT JSON)"
    };
    let result = sqlx::raw_sql(AssertSqlSafe(format!("EXPLAIN {options} {sql}")))
        .fetch_one(&mut *conn)
        .await;
    let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await;
    let raw: String = result?.try_get_unchecked(0)?;
    let mut plan = plan::parse_postgres(&raw).map_err(AppError::Invalid)?;
    plan.analyzed = analyze;
    Ok(plan)
}

#[cfg(test)]
mod tests {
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
        assert!(
            d.stats.owner.is_some() && d.stats.last_analyzed.as_deref().unwrap().ends_with('Z')
        );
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
        assert!(ddl.contains(
            "COMMENT ON TABLE rp_detail.customers IS 'One row per account. It''s quoted.';"
        ));
        assert!(
            ddl.contains(
                "COMMENT ON COLUMN rp_detail.customers.mrr IS 'Monthly recurring revenue';"
            )
        );

        let bare = table_ddl(
            &pool,
            "rp_detail",
            "customers",
            DdlOptions {
                indexes: false,
                comments: false,
                qualify: false,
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
}
