use sqlx::mysql::{MySqlPool, MySqlRow};
use sqlx::{AssertSqlSafe, Row};

use super::plan;
use super::{
    CheckConstraint, ColumnDetail, DdlOptions, ForeignKey, Grant, IndexDetail, Plan, ServerGroup,
    ServerObject, TableDetail, TableStats, grant_statements, is_plain_grantee,
};
use crate::db::TableKind;
use crate::db::change::Charset;
use crate::db::drivers::mysql::quote_ident;
use crate::error::{AppError, AppResult};

/// Text out of a column that may arrive as bytes (information_schema and SHOW
/// output use utf8 or binary depending on the server).
pub(crate) fn text(r: &MySqlRow, i: usize) -> AppResult<Option<String>> {
    if let Ok(v) = r.try_get_unchecked::<Option<String>, _>(i) {
        return Ok(v);
    }
    Ok(r.try_get_unchecked::<Option<Vec<u8>>, _>(i)?
        .map(|b| String::from_utf8_lossy(&b).into_owned()))
}

fn req(r: &MySqlRow, i: usize) -> AppResult<String> {
    Ok(text(r, i)?.unwrap_or_default())
}

fn numeric_type(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    [
        "int", "decimal", "numeric", "float", "double", "bit", "real",
    ]
    .iter()
    .any(|k| t.starts_with(k) || t.contains(k))
}

/// The default as SQL would write it: literals quoted, expressions as they are.
fn default_text(raw: Option<String>, column_type: &str, extra: &str) -> Option<String> {
    let raw = raw?;
    if extra.to_ascii_uppercase().contains("DEFAULT_GENERATED") {
        return Some(raw);
    }
    if numeric_type(column_type) && raw.parse::<f64>().is_ok() {
        return Some(raw);
    }
    Some(format!("'{}'", raw.replace('\'', "''")))
}

fn rows_to_fks(rows: &[MySqlRow]) -> AppResult<Vec<ForeignKey>> {
    // One row per column of each key; gather them in order.
    let mut out: Vec<ForeignKey> = Vec::new();
    for r in rows {
        let (name, fs, ft) = (req(r, 0)?, req(r, 1)?, req(r, 2)?);
        let (col, to_col) = (req(r, 3)?, req(r, 7)?);
        match out
            .iter_mut()
            .find(|f| f.name == name && f.from_schema == fs && f.from_table == ft)
        {
            Some(f) => {
                f.from_columns.push(col);
                f.to_columns.push(to_col);
            }
            None => out.push(ForeignKey {
                name,
                from_schema: fs,
                from_table: ft,
                from_columns: vec![col],
                to_schema: req(r, 5)?,
                to_table: req(r, 6)?,
                to_columns: vec![to_col],
                on_update: req(r, 8)?,
                on_delete: req(r, 9)?,
            }),
        }
    }
    Ok(out)
}

const FK_SELECT: &str = "SELECT CAST(k.CONSTRAINT_NAME AS CHAR), CAST(k.TABLE_SCHEMA AS CHAR), CAST(k.TABLE_NAME AS CHAR), CAST(k.COLUMN_NAME AS CHAR), \
    k.ORDINAL_POSITION, CAST(k.REFERENCED_TABLE_SCHEMA AS CHAR), CAST(k.REFERENCED_TABLE_NAME AS CHAR), CAST(k.REFERENCED_COLUMN_NAME AS CHAR), \
    CAST(r.UPDATE_RULE AS CHAR), CAST(r.DELETE_RULE AS CHAR) \
    FROM information_schema.KEY_COLUMN_USAGE k \
    JOIN information_schema.REFERENTIAL_CONSTRAINTS r ON r.CONSTRAINT_SCHEMA = k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME = k.CONSTRAINT_NAME AND r.TABLE_NAME = k.TABLE_NAME \
    WHERE k.REFERENCED_TABLE_NAME IS NOT NULL AND ";

pub async fn table_detail(pool: &MySqlPool, schema: &str, table: &str) -> AppResult<TableDetail> {
    let head = sqlx::query(
        "SELECT CAST(TABLE_TYPE AS CHAR), CAST(TABLE_ROWS AS SIGNED), CAST(DATA_LENGTH + INDEX_LENGTH AS SIGNED), CAST(TABLE_COMMENT AS CHAR) \
         FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await?
    .ok_or_else(|| AppError::UnknownTable(format!("{schema}.{table}")))?;
    let is_view = req(&head, 0)?.contains("VIEW");

    let col_rows = sqlx::query(
        "SELECT CAST(COLUMN_NAME AS CHAR), CAST(COLUMN_TYPE AS CHAR), IS_NULLABLE = 'NO', CAST(COLUMN_DEFAULT AS CHAR), CAST(EXTRA AS CHAR), \
                CAST(COLUMN_COMMENT AS CHAR) \
         FROM information_schema.COLUMNS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?;

    let stat_rows = sqlx::query(
        "SELECT CAST(INDEX_NAME AS CHAR), NON_UNIQUE, CAST(COLUMN_NAME AS CHAR), CAST(INDEX_TYPE AS CHAR) \
         FROM information_schema.STATISTICS WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ? ORDER BY INDEX_NAME, SEQ_IN_INDEX",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await?;
    let mut indexes: Vec<IndexDetail> = Vec::new();
    for r in &stat_rows {
        let name = req(r, 0)?;
        let col = text(r, 2)?.unwrap_or_else(|| "(expression)".into());
        match indexes.iter_mut().find(|i| i.name == name) {
            Some(i) => i.columns.push(col),
            None => indexes.push(IndexDetail {
                primary: name == "PRIMARY",
                unique: r.try_get::<i64, _>(1)? == 0,
                method: req(r, 3)?.to_lowercase(),
                size_bytes: None,
                columns: vec![col],
                name,
            }),
        }
    }
    // Index sizes sit in a system table that not every account may read.
    if let Ok(rows) = sqlx::query(
        "SELECT CAST(index_name AS CHAR), CAST(stat_value * @@innodb_page_size AS SIGNED) FROM mysql.innodb_index_stats \
         WHERE database_name = ? AND table_name = ? AND stat_name = 'size'",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await
    {
        for r in &rows {
            if let (Some(name), Ok(size)) = (text(r, 0)?, r.try_get::<i64, _>(1))
                && let Some(i) = indexes.iter_mut().find(|i| i.name == name)
            {
                i.size_bytes = Some(size);
            }
        }
    }
    indexes.sort_by(|a, b| b.primary.cmp(&a.primary).then(a.name.cmp(&b.name)));

    let foreign_keys = rows_to_fks(
        &sqlx::query(AssertSqlSafe(format!("{FK_SELECT}k.TABLE_SCHEMA = ? AND k.TABLE_NAME = ? ORDER BY k.CONSTRAINT_NAME, k.ORDINAL_POSITION")))
            .bind(schema)
            .bind(table)
            .fetch_all(pool)
            .await?,
    )?;
    let referenced_by = rows_to_fks(
        &sqlx::query(AssertSqlSafe(format!(
            "{FK_SELECT}k.REFERENCED_TABLE_SCHEMA = ? AND k.REFERENCED_TABLE_NAME = ? ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION"
        )))
        .bind(schema)
        .bind(table)
        .fetch_all(pool)
        .await?,
    )?;

    // CHECK constraints exist from MySQL 8.0.16; older servers just have none.
    let mut checks = Vec::new();
    if let Ok(rows) = sqlx::query(
        "SELECT CAST(cc.CONSTRAINT_NAME AS CHAR), CAST(cc.CHECK_CLAUSE AS CHAR) FROM information_schema.TABLE_CONSTRAINTS tc \
         JOIN information_schema.CHECK_CONSTRAINTS cc ON cc.CONSTRAINT_SCHEMA = tc.CONSTRAINT_SCHEMA AND cc.CONSTRAINT_NAME = tc.CONSTRAINT_NAME \
         WHERE tc.TABLE_SCHEMA = ? AND tc.TABLE_NAME = ? AND tc.CONSTRAINT_TYPE = 'CHECK' ORDER BY cc.CONSTRAINT_NAME",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(pool)
    .await
    {
        for r in &rows {
            checks.push(CheckConstraint { name: req(r, 0)?, definition: format!("CHECK {}", req(r, 1)?) });
        }
    }

    let mut columns = Vec::new();
    for r in &col_rows {
        let name = req(r, 0)?;
        let data_type = req(r, 1)?;
        let extra = req(r, 4)?;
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
        if checks
            .iter()
            .any(|c| c.definition.contains(&format!("`{name}`")))
        {
            keys.push("CHECK".into());
        }
        let lower = extra.to_ascii_lowercase();
        let comment = req(r, 5)?;
        columns.push(ColumnDetail {
            default: if lower.contains("generated") && !lower.contains("default_generated") {
                None
            } else {
                default_text(text(r, 3)?, &data_type, &extra)
            },
            generated: if lower.contains("auto_increment") {
                Some("auto_increment".into())
            } else if lower.contains("virtual generated") || lower.contains("stored generated") {
                Some("generated".into())
            } else {
                None
            },
            not_null: r.try_get::<i64, _>(2)? != 0,
            comment: (!comment.is_empty()).then_some(comment),
            keys,
            data_type,
            name,
        });
    }

    let table_comment = req(&head, 3)?;
    Ok(TableDetail {
        schema: schema.into(),
        name: table.into(),
        kind: if is_view {
            TableKind::View
        } else {
            TableKind::Table
        },
        object: Default::default(),
        columns,
        indexes,
        foreign_keys,
        referenced_by,
        checks,
        stats: TableStats {
            rows_estimate: if is_view {
                None
            } else {
                head.try_get::<Option<i64>, _>(1)?
            },
            total_bytes: if is_view {
                None
            } else {
                head.try_get::<Option<i64>, _>(2)?
            },
            owner: None,
            last_analyzed: None,
            comment: (!is_view && !table_comment.is_empty()).then_some(table_comment),
        },
    })
}

/// MySQL writes its own DDL. Its indexes and comments live inside the CREATE
/// statement, so those two options cannot be left out; qualifying and grants apply.
/// A table has no owner in MySQL, so only the privileges granted on it are added.
pub async fn table_ddl(
    pool: &MySqlPool,
    schema: &str,
    table: &str,
    options: DdlOptions,
) -> AppResult<String> {
    let exists = sqlx::query(
        "SELECT 1 FROM information_schema.TABLES WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
    )
    .bind(schema)
    .bind(table)
    .fetch_optional(pool)
    .await?
    .is_some();
    if !exists {
        return Err(AppError::UnknownTable(format!("{schema}.{table}")));
    }
    let qualified = format!("{}.{}", quote_ident(schema), quote_ident(table));
    let row = sqlx::raw_sql(AssertSqlSafe(format!("SHOW CREATE TABLE {qualified}")))
        .fetch_one(pool)
        .await?;
    let mut ddl = req(&row, 1)?;
    if options.qualify {
        for kw in ["CREATE TABLE ", "VIEW "] {
            let bare = format!("{kw}{}", quote_ident(table));
            if let Some(at) = ddl.find(&bare) {
                ddl.replace_range(at..at + bare.len(), &format!("{kw}{qualified}"));
                break;
            }
        }
    }
    let mut out = format!("{};\n", ddl.trim_end().trim_end_matches(';'));
    if options.grants {
        // The server writes each grantee already quoted, as 'user'@'host'.
        let rows = sqlx::query(
            "SELECT GRANTEE, PRIVILEGE_TYPE, IS_GRANTABLE FROM information_schema.TABLE_PRIVILEGES \
             WHERE TABLE_SCHEMA = ? AND TABLE_NAME = ?",
        )
        .bind(schema)
        .bind(table)
        .fetch_all(pool)
        .await?;
        let grants: Vec<Grant> = rows
            .iter()
            .map(|r| {
                Ok(Grant {
                    grantee: req(r, 0)?,
                    privilege: req(r, 1)?,
                    grantable: req(r, 2)? == "YES",
                })
            })
            .collect::<AppResult<_>>()?;
        // A grantee that is not a plain 'user'@'host' is left out, not written.
        let before = grants.len();
        let grants: Vec<Grant> = grants
            .into_iter()
            .filter(|g| is_plain_grantee(&g.grantee))
            .collect();
        let skipped = before - grants.len();
        let on = if options.qualify {
            qualified
        } else {
            quote_ident(table)
        };
        let lines = grant_statements(&on, &grants);
        if !lines.is_empty() {
            out.push('\n');
            for l in lines {
                out.push_str(&l);
                out.push('\n');
            }
        }
        if skipped > 0 {
            out.push_str(&format!(
                "\n-- {skipped} grant(s) left out: the account name has a quote or backslash.\n"
            ));
        }
    }
    Ok(out)
}

pub async fn relations(pool: &MySqlPool, schema: &str) -> AppResult<Vec<ForeignKey>> {
    rows_to_fks(
        &sqlx::query(AssertSqlSafe(format!("{FK_SELECT}k.TABLE_SCHEMA = ? AND k.REFERENCED_TABLE_SCHEMA = k.TABLE_SCHEMA ORDER BY k.TABLE_NAME, k.CONSTRAINT_NAME, k.ORDINAL_POSITION")))
            .bind(schema)
            .fetch_all(pool)
            .await?,
    )
}

/// In a READ ONLY transaction that is always rolled back. `EXPLAIN ANALYZE`
/// needs MySQL 8.0.18; the plain form uses the same tree format from 8.0.16.
pub async fn explain(pool: &MySqlPool, sql: &str, analyze: bool) -> AppResult<Plan> {
    let mut conn = pool.acquire().await?;
    sqlx::raw_sql("START TRANSACTION READ ONLY")
        .execute(&mut *conn)
        .await?;
    let prefix = if analyze {
        "EXPLAIN ANALYZE"
    } else {
        "EXPLAIN FORMAT=TREE"
    };
    let result = sqlx::raw_sql(AssertSqlSafe(format!("{prefix} {sql}")))
        .fetch_all(&mut *conn)
        .await;
    let _ = sqlx::raw_sql("ROLLBACK").execute(&mut *conn).await;
    let rows = result?;
    let mut raw = String::new();
    for r in &rows {
        raw.push_str(&req(r, 0)?);
        raw.push('\n');
    }
    let mut plan = plan::parse_mysql_tree(&raw);
    plan.analyzed = analyze;
    Ok(plan)
}

#[cfg(test)]
#[path = "../../../tests/unit/db/detail/mysql.rs"]
mod tests;

/// Name and detail of each kind of server object, all from
/// `information_schema`, which shows a user only what they may see and holds no
/// password.
const SERVER_OBJECTS: &[(&str, &str)] = &[
    (
        "character sets",
        "SELECT CHARACTER_SET_NAME, DEFAULT_COLLATE_NAME FROM information_schema.CHARACTER_SETS ORDER BY 1",
    ),
    (
        "collations",
        "SELECT COLLATION_NAME, CHARACTER_SET_NAME FROM information_schema.COLLATIONS ORDER BY 1",
    ),
    (
        "engines",
        "SELECT ENGINE, SUPPORT FROM information_schema.ENGINES ORDER BY 1",
    ),
    (
        "plugins",
        "SELECT PLUGIN_NAME, PLUGIN_STATUS FROM information_schema.PLUGINS ORDER BY 1",
    ),
    (
        "users",
        "SELECT DISTINCT GRANTEE, NULL FROM information_schema.USER_PRIVILEGES ORDER BY 1",
    ),
];

pub async fn server_objects(pool: &MySqlPool) -> Vec<ServerGroup> {
    let mut groups = Vec::new();
    for &(label, sql) in SERVER_OBJECTS {
        let read = async {
            let rows = sqlx::query(sql).fetch_all(pool).await?;
            rows.iter()
                .map(|r| {
                    Ok(ServerObject {
                        name: req(r, 0)?,
                        detail: text(r, 1)?,
                    })
                })
                .collect()
        };
        groups.push(ServerGroup::new(label, read.await));
    }
    groups
}

/// Every character set the server has, with its collations. MariaDB lists some
/// collations that belong to no one set; those are left out.
pub async fn charsets(pool: &MySqlPool) -> AppResult<Vec<Charset>> {
    let rows = sqlx::query(
        "SELECT CHARACTER_SET_NAME, COLLATION_NAME, IS_DEFAULT FROM information_schema.COLLATIONS \
         WHERE CHARACTER_SET_NAME IS NOT NULL ORDER BY 1, 2",
    )
    .fetch_all(pool)
    .await?;
    let mut sets: Vec<Charset> = Vec::new();
    for r in &rows {
        let (Some(name), Some(collation)) = (text(r, 0)?, text(r, 1)?) else {
            continue;
        };
        if sets.last().is_none_or(|s| s.name != name) {
            sets.push(Charset {
                name,
                default_collation: String::new(),
                collations: Vec::new(),
            });
        }
        let set = sets.last_mut().expect("just pushed");
        if text(r, 2)?.is_some_and(|d| d.eq_ignore_ascii_case("yes")) {
            set.default_collation = collation.clone();
        }
        set.collations.push(collation);
    }
    Ok(sets)
}
