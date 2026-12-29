use sqlx::postgres::PgPool;
use sqlx::postgres::types::Oid;
use sqlx::{AssertSqlSafe, Row};

use super::plan;
use super::{
    CheckConstraint, ColumnDetail, DdlOptions, ForeignKey, Grant, IndexDetail, Plan, ServerGroup,
    ServerObject, TableDetail, TableStats, grant_statements,
};
use crate::db::TableKind;
use crate::db::detail::ObjectType;
use crate::db::drivers::postgres::quote_ident;
use crate::error::{AppError, AppResult};

/// User-defined types, skipping any whose name would need quoting (the name
/// goes into the column definition as plain text). Array types are left out;
/// the dialog adds `[]` itself.
pub async fn custom_types(pool: &PgPool) -> AppResult<Vec<String>> {
    let rows = sqlx::query(
        "SELECT CASE WHEN n.nspname = 'public' THEN t.typname::text ELSE n.nspname::text || '.' || t.typname::text END \
         FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace \
         WHERE n.nspname NOT IN ('pg_catalog', 'information_schema', 'pg_toast') \
           AND n.nspname::text NOT LIKE 'pg\\_temp\\_%' AND n.nspname::text NOT LIKE 'pg\\_toast\\_temp\\_%' \
           AND t.typtype IN ('b', 'd', 'e') AND t.typcategory <> 'A' \
           AND t.typname::text ~ '^[a-z_][a-z0-9_]*$' AND n.nspname::text ~ '^[a-z_][a-z0-9_]*$' \
         ORDER BY 1 LIMIT 500",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| Ok(r.try_get::<String, _>(0)?))
        .collect()
}

/// Name and detail of each kind of server object. Everything is written out as
/// `pg_catalog`'s own, because these run on the app pool (see CLAUDE.md), and
/// no option or password column is selected.
const SERVER_OBJECTS: &[(&str, &str)] = &[
    (
        "access methods",
        "SELECT amname::text, amtype::text FROM pg_catalog.pg_am ORDER BY 1",
    ),
    (
        "casts",
        "SELECT pg_catalog.concat(pg_catalog.format_type(castsource, NULL), ' → ', pg_catalog.format_type(casttarget, NULL)), \
         castcontext::text FROM pg_catalog.pg_cast ORDER BY 1",
    ),
    (
        "event triggers",
        "SELECT evtname::text, evtevent::text FROM pg_catalog.pg_event_trigger ORDER BY 1",
    ),
    (
        "extensions",
        "SELECT extname::text, extversion::text FROM pg_catalog.pg_extension ORDER BY 1",
    ),
    (
        "foreign data wrappers",
        "SELECT fdwname::text, NULL::text FROM pg_catalog.pg_foreign_data_wrapper ORDER BY 1",
    ),
    (
        "foreign servers",
        "SELECT s.srvname::text, w.fdwname::text FROM pg_catalog.pg_foreign_server s \
         JOIN pg_catalog.pg_foreign_data_wrapper w ON w.oid OPERATOR(pg_catalog.=) s.srvfdw ORDER BY 1",
    ),
    (
        "languages",
        "SELECT lanname::text, NULL::text FROM pg_catalog.pg_language ORDER BY 1",
    ),
    (
        "roles",
        "SELECT rolname::text, pg_catalog.concat_ws(', ', \
         CASE WHEN rolsuper THEN 'superuser' END, CASE WHEN rolcanlogin THEN 'login' END) \
         FROM pg_catalog.pg_roles ORDER BY 1",
    ),
    (
        "tablespaces",
        "SELECT spcname::text, NULL::text FROM pg_catalog.pg_tablespace ORDER BY 1",
    ),
];

/// The catalog's one-letter codes in words.
fn server_detail(label: &str, raw: String) -> Option<String> {
    let text = match (label, raw.as_str()) {
        ("access methods", "i") => "index",
        ("access methods", "t") => "table",
        ("casts", "i") => "implicit",
        ("casts", "a") => "assignment",
        ("casts", "e") => "explicit",
        _ => &raw,
    };
    (!text.is_empty()).then(|| text.to_string())
}

pub async fn server_objects(pool: &PgPool) -> Vec<ServerGroup> {
    let mut groups = Vec::new();
    for &(label, sql) in SERVER_OBJECTS {
        let read = async {
            let rows = sqlx::query(sql).fetch_all(pool).await?;
            rows.iter()
                .map(|r| {
                    let raw = r.try_get::<Option<String>, _>(1)?;
                    Ok(ServerObject {
                        name: r.try_get(0)?,
                        detail: raw.and_then(|d| server_detail(label, d)),
                    })
                })
                .collect()
        };
        groups.push(ServerGroup::new(label, read.await));
    }
    groups
}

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
    (SELECT pg_catalog.array_agg(att.attname::text ORDER BY k.ord) FROM pg_catalog.unnest(con.conkey) WITH ORDINALITY k(attnum, ord) \
       JOIN pg_attribute att ON att.attrelid = con.conrelid AND att.attnum = k.attnum), \
    rns.nspname::text, rcl.relname::text, \
    (SELECT pg_catalog.array_agg(att.attname::text ORDER BY k.ord) FROM pg_catalog.unnest(con.confkey) WITH ORDINALITY k(attnum, ord) \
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
        "SELECT a.attname::text, pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull, pg_catalog.pg_get_expr(d.adbin, d.adrelid), \
                a.attidentity::text, a.attgenerated::text, pg_catalog.col_description(a.attrelid, a.attnum) \
         FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum \
         WHERE a.attrelid = $1 AND a.attnum > 0 AND NOT a.attisdropped ORDER BY a.attnum",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;

    let idx_rows = sqlx::query(
        "SELECT ic.relname::text, i.indisunique, i.indisprimary, am.amname::text, pg_catalog.pg_relation_size(ic.oid)::bigint, \
                (SELECT pg_catalog.array_agg(pg_catalog.pg_get_indexdef(i.indexrelid, k, true) ORDER BY k) FROM pg_catalog.generate_series(1, i.indnkeyatts::int) k) \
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
        "SELECT con.conname::text, pg_catalog.pg_get_constraintdef(con.oid, true), \
                (SELECT pg_catalog.array_agg(att.attname::text) FROM pg_catalog.unnest(con.conkey) k(attnum) \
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
                (_, "s" | "v") => Some("generated".into()),
                _ => None,
            },
            keys,
            comment: r.try_get(6)?,
            name,
        });
    }

    let st = sqlx::query(
        "SELECT c.reltuples::bigint, pg_catalog.pg_total_relation_size(c.oid)::bigint, pg_catalog.pg_get_userbyid(c.relowner)::text, pg_catalog.obj_description(c.oid, 'pg_class'), \
                (SELECT pg_catalog.to_char(greatest(s.last_analyze, s.last_autoanalyze) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"') \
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
        object: match rel.relkind.as_str() {
            "m" => ObjectType::MaterializedView,
            "f" => ObjectType::ForeignTable,
            _ => ObjectType::Ordinary,
        },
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
    let parts = table_ddl_parts(pool, schema, table, options).await?;
    Ok([parts.create, parts.indexes, parts.foreign_keys, parts.rest].concat())
}

/// The options of an identity column's sequence that are not what it would get
/// anyway, as ` (…)`.
async fn identity_options(
    pool: &PgPool,
    table: sqlx::postgres::types::Oid,
    column: &str,
) -> AppResult<String> {
    // Only columns are selected and the text is made here, so nothing is called
    // that could be planted on the search path.
    let row = sqlx::query(
        "SELECT s.seqincrement, s.seqmin, s.seqmax, s.seqstart, s.seqcache, s.seqcycle, a.atttypid::int8 \
         FROM pg_catalog.pg_attribute a \
         JOIN pg_catalog.pg_depend d ON d.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass::pg_catalog.oid AND d.refobjid = a.attrelid \
             AND d.refobjsubid = a.attnum AND d.deptype = 'i' \
         JOIN pg_catalog.pg_sequence s ON s.seqrelid = d.objid \
         WHERE a.attrelid = $1 AND a.attname = $2",
    )
    .bind(table)
    .bind(column)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(String::new());
    };
    let (increment, min, max, start): (i64, i64, i64, i64) = (
        row.try_get(0)?,
        row.try_get(1)?,
        row.try_get(2)?,
        row.try_get(3)?,
    );
    let (cache, cycle, type_oid): (i64, bool, i64) =
        (row.try_get(4)?, row.try_get(5)?, row.try_get(6)?);
    // int2, else int4, else int8.
    let (low, high) = match type_oid {
        21 => (i64::from(i16::MIN), i64::from(i16::MAX)),
        23 => (i64::from(i32::MIN), i64::from(i32::MAX)),
        _ => (i64::MIN, i64::MAX),
    };
    let up = increment > 0;
    let mut options = Vec::new();
    if increment != 1 {
        options.push(format!("INCREMENT BY {increment}"));
    }
    if min != if up { 1 } else { low } {
        options.push(format!("MINVALUE {min}"));
    }
    if max != if up { high } else { -1 } {
        options.push(format!("MAXVALUE {max}"));
    }
    if start != if up { min } else { max } {
        options.push(format!("START WITH {start}"));
    }
    if cache != 1 {
        options.push(format!("CACHE {cache}"));
    }
    if cycle {
        options.push("CYCLE".into());
    }
    let options = options.join(" ");
    Ok(if options.is_empty() {
        options
    } else {
        format!(" ({options})")
    })
}

/// A table's DDL in pieces, so a whole schema can put every foreign key after every table.
pub struct DdlParts {
    /// The table or view.
    pub create: String,
    /// A table's indexes that no constraint made.
    pub indexes: String,
    /// Only with `fk_last`.
    pub foreign_keys: String,
    /// Comments and grants.
    pub rest: String,
}

pub async fn table_ddl_parts(
    pool: &PgPool,
    schema: &str,
    table: &str,
    options: DdlOptions,
) -> AppResult<DdlParts> {
    let rel = find(pool, schema, table).await?;
    let name = if options.qualify {
        format!("{}.{}", qi(schema), qi(table))
    } else {
        qi(table)
    };

    if rel.kind == TableKind::View {
        let def: String = sqlx::query("SELECT pg_catalog.pg_get_viewdef($1, true)")
            .bind(rel.oid)
            .fetch_one(pool)
            .await?
            .try_get(0)?;
        let what = if rel.relkind == "m" {
            "MATERIALIZED VIEW"
        } else {
            "VIEW"
        };
        let unfilled = if options.no_data && rel.relkind == "m" {
            "\nWITH NO DATA"
        } else {
            ""
        };
        // `pg_get_viewdef` leaves these out, and they decide who may see what.
        // Joined here: a function called from SQL is looked up along the
        // search path, where one may have been planted.
        let reloptions: Option<Vec<String>> =
            sqlx::query("SELECT reloptions FROM pg_catalog.pg_class WHERE oid = $1")
                .bind(rel.oid)
                .fetch_one(pool)
                .await?
                .try_get(0)?;
        let with = reloptions.map_or_else(String::new, |o| format!(" WITH ({})", o.join(", ")));
        let mut out = format!(
            "CREATE {what} {name}{with} AS\n{}{unfilled};\n",
            def.trim().trim_end_matches(';')
        );
        if options.comments {
            comments(pool, &rel, &name, &mut out).await?;
        }
        if options.grants {
            access(pool, &rel, &name, &mut out).await?;
        }
        return Ok(DdlParts {
            create: out,
            indexes: String::new(),
            foreign_keys: String::new(),
            rest: String::new(),
        });
    }

    let detail = table_detail(pool, schema, table).await?;
    let mut lines: Vec<String> = Vec::new();
    for c in &detail.columns {
        let (data_type, default) = if options.keep_sequences {
            (c.data_type.clone(), c.default.clone())
        } else {
            serial_form(&c.data_type, &c.default)
        };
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
                l.push_str(&identity_options(pool, rel.oid, &c.name).await?);
            }
            Some(_) => {
                let row = sqlx::query(
                    "SELECT pg_catalog.pg_get_expr(d.adbin, d.adrelid), a.attgenerated::text FROM pg_attrdef d JOIN pg_attribute a ON a.attrelid = d.adrelid AND a.attnum = d.adnum \
                     WHERE d.adrelid = $1 AND a.attname = $2",
                )
                .bind(rel.oid)
                .bind(&c.name)
                .fetch_optional(pool)
                .await?;
                let (expr, stored): (String, String) = match row {
                    Some(r) => (r.try_get(0)?, r.try_get(1)?),
                    None => Default::default(),
                };
                let kind = if stored == "v" { "VIRTUAL" } else { "STORED" };
                l.push_str(&format!(" GENERATED ALWAYS AS ({expr}) {kind}"));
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
        "SELECT conname::text, pg_catalog.pg_get_constraintdef(oid, true), contype::text FROM pg_constraint WHERE conrelid = $1 AND contype IN ('p', 'u', 'f', 'c', 'x') \
         ORDER BY CASE contype WHEN 'p' THEN 1 WHEN 'u' THEN 2 WHEN 'f' THEN 3 ELSE 4 END, conname",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;
    // With `fk_last`, foreign keys are written after the table and its indexes, so tables can be created in any order.
    let mut later: Vec<(String, String)> = Vec::new();
    for r in &cons {
        let (n, def, kind): (String, String, String) =
            (r.try_get(0)?, r.try_get(1)?, r.try_get(2)?);
        if options.fk_last && kind == "f" {
            later.push((n, def));
        } else {
            lines.push(format!("    CONSTRAINT {} {def}", qi(&n)));
        }
    }
    let out = format!("CREATE TABLE {name} (\n{}\n);\n", lines.join(",\n"));

    let mut indexes = String::new();
    if options.indexes {
        let rows = sqlx::query(
            "SELECT pg_catalog.pg_get_indexdef(i.indexrelid) FROM pg_index i JOIN pg_class ic ON ic.oid = i.indexrelid \
             WHERE i.indrelid = $1 AND NOT EXISTS (SELECT 1 FROM pg_constraint c WHERE c.conindid = i.indexrelid AND c.conrelid = i.indrelid) \
             ORDER BY ic.relname",
        )
        .bind(rel.oid)
        .fetch_all(pool)
        .await?;
        if !rows.is_empty() {
            indexes.push('\n');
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
            indexes.push_str(&def);
            indexes.push_str(";\n");
        }
    }
    let mut foreign_keys = String::new();
    if !later.is_empty() {
        foreign_keys.push('\n');
        for (n, def) in &later {
            foreign_keys.push_str(&format!(
                "ALTER TABLE ONLY {name}\n    ADD CONSTRAINT {} {def};\n",
                qi(n)
            ));
        }
    }
    let mut rest = String::new();
    if options.comments {
        comments(pool, &rel, &name, &mut rest).await?;
    }
    if options.grants {
        access(pool, &rel, &name, &mut rest).await?;
    }
    Ok(DdlParts {
        create: out,
        indexes,
        foreign_keys,
        rest,
    })
}

/// The owner and the privileges other roles hold. What the owner holds on its own object is implied, so it is not
/// repeated, and column-level privileges are not read.
async fn access(pool: &PgPool, rel: &Rel, name: &str, out: &mut String) -> AppResult<()> {
    let owner: String = sqlx::query(
        "SELECT pg_catalog.pg_get_userbyid(relowner)::text FROM pg_class WHERE oid = $1",
    )
    .bind(rel.oid)
    .fetch_one(pool)
    .await?
    .try_get(0)?;
    let kind = match rel.relkind.as_str() {
        "v" => "VIEW",
        "m" => "MATERIALIZED VIEW",
        _ => "TABLE",
    };
    let rows = sqlx::query(
        "SELECT CASE WHEN a.grantee = 0::pg_catalog.oid THEN NULL ELSE pg_catalog.pg_get_userbyid(a.grantee)::text END, a.privilege_type::text, a.is_grantable \
         FROM pg_class c CROSS JOIN LATERAL pg_catalog.aclexplode(c.relacl) a WHERE c.oid = $1 AND a.grantee <> c.relowner",
    )
    .bind(rel.oid)
    .fetch_all(pool)
    .await?;
    let mut grants = Vec::new();
    for r in rows {
        let who: Option<String> = r.try_get(0)?;
        grants.push(Grant {
            grantee: who.map_or_else(|| "PUBLIC".to_string(), |w| qi(&w)),
            privilege: r.try_get(1)?,
            grantable: r.try_get(2)?,
        });
    }
    out.push('\n');
    out.push_str(&format!("ALTER {kind} {name} OWNER TO {};\n", qi(&owner)));
    for g in grant_statements(&format!("TABLE {name}"), &grants) {
        out.push_str(&g);
        out.push('\n');
    }
    Ok(())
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
    let table_comment: Option<String> =
        sqlx::query("SELECT pg_catalog.obj_description($1, 'pg_class')")
            .bind(rel.oid)
            .fetch_one(pool)
            .await?
            .try_get(0)?;
    let cols = sqlx::query(
        "SELECT attname::text, pg_catalog.col_description(attrelid, attnum) FROM pg_attribute WHERE attrelid = $1 AND attnum > 0 AND NOT attisdropped \
         AND pg_catalog.col_description(attrelid, attnum) IS NOT NULL ORDER BY attnum",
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
            match rel.relkind.as_str() {
                "m" => "MATERIALIZED VIEW",
                "v" => "VIEW",
                _ => "TABLE",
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
#[path = "../../../tests/unit/db/detail/postgres.rs"]
mod tests;
