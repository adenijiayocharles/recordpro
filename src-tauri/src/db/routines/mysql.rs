//! Routines on MySQL and MariaDB.

use sqlx::mysql::MySqlPool;
use sqlx::{AssertSqlSafe, Row};

use super::{ParamMode, Parameter, RoutineDetail, RoutineInfo, RoutineKind};
use crate::db::detail::mysql::text;
use crate::db::drivers::mysql::quote_ident;
use crate::error::{AppError, AppResult};

fn kind_of(word: &str) -> RoutineKind {
    if word.eq_ignore_ascii_case("FUNCTION") {
        RoutineKind::Function
    } else {
        RoutineKind::Procedure
    }
}

/// The routines of one database that this user may know about.
pub async fn list(pool: &MySqlPool, schema: &str) -> AppResult<Vec<RoutineInfo>> {
    let rows = sqlx::query(
        "SELECT CAST(ROUTINE_NAME AS CHAR), CAST(ROUTINE_TYPE AS CHAR) FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = ? ORDER BY ROUTINE_NAME, ROUTINE_TYPE",
    )
    .bind(schema)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(RoutineInfo {
                name: text(r, 0)?.unwrap_or_default(),
                kind: kind_of(&text(r, 1)?.unwrap_or_default()),
            })
        })
        .collect()
}

/// The name as the server has it, for a routine it lists.
pub(super) async fn listed(
    pool: &MySqlPool,
    schema: &str,
    name: &str,
    kind: RoutineKind,
) -> AppResult<Option<String>> {
    let row = sqlx::query(
        "SELECT CAST(ROUTINE_NAME AS CHAR) FROM information_schema.ROUTINES \
         WHERE ROUTINE_SCHEMA = ? AND ROUTINE_NAME = ? AND ROUTINE_TYPE = ?",
    )
    .bind(schema)
    .bind(name)
    .bind(kind.sql())
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        Some(r) => text(&r, 0)?,
        None => None,
    })
}

pub async fn detail(
    pool: &MySqlPool,
    schema: &str,
    name: &str,
    kind: RoutineKind,
) -> AppResult<RoutineDetail> {
    let name = listed(pool, schema, name, kind).await?.ok_or_else(|| {
        AppError::Invalid(format!(
            "There is no {} called {name} in {schema}",
            kind.sql().to_lowercase()
        ))
    })?;
    // Columns: name, sql_mode, the statement, client character set, collation, database collation.
    let show = sqlx::raw_sql(AssertSqlSafe(format!(
        "SHOW CREATE {} {}.{}",
        kind.sql(),
        quote_ident(schema),
        quote_ident(&name)
    )))
    .fetch_one(pool)
    .await?;
    let rows = sqlx::query(
        "SELECT ORDINAL_POSITION, CAST(PARAMETER_MODE AS CHAR), CAST(PARAMETER_NAME AS CHAR), \
         CAST(DATA_TYPE AS CHAR), CAST(DTD_IDENTIFIER AS CHAR) FROM information_schema.PARAMETERS \
         WHERE SPECIFIC_SCHEMA = ? AND SPECIFIC_NAME = ? AND ROUTINE_TYPE = ? ORDER BY ORDINAL_POSITION",
    )
    .bind(schema)
    .bind(&name)
    .bind(kind.sql())
    .fetch_all(pool)
    .await?;
    let mut parameters = Vec::new();
    let mut returns = None;
    for r in &rows {
        let type_label = text(r, 4)?.unwrap_or_default();
        // Position 0 is what a function returns.
        if r.try_get_unchecked::<i64, _>(0)? == 0 {
            returns = Some(type_label);
            continue;
        }
        parameters.push(Parameter {
            mode: match text(r, 1)?.as_deref() {
                Some("OUT") => ParamMode::Out,
                Some("INOUT") => ParamMode::Inout,
                _ => ParamMode::In,
            },
            name: text(r, 2)?.unwrap_or_default(),
            data_type: text(r, 3)?.unwrap_or_default().to_lowercase(),
            type_label,
        });
    }
    Ok(RoutineDetail {
        definition: text(&show, 2)?,
        sql_mode: text(&show, 1)?.unwrap_or_default(),
        charset: text(&show, 3)?.unwrap_or_default(),
        collation: text(&show, 4)?.unwrap_or_default(),
        parameters,
        returns,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/db/routines/mysql.rs"]
mod tests;
