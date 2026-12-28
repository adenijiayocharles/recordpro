//! Which exporter writes the script, and what each needs to know first. A tool
//! is used only when asked for, and its failure is never papered over.

use std::path::Path;

use sqlx::Row;

use crate::connection::config::ConnectionConfig;
use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::tools::find::{self, Tool, ToolStatus};
use crate::transfer::schema_export::{
    Contents, Engine, ExportRequest, ObjectKind, mysql, postgres, tools,
};

/// What a dump tool needs to reach the data source itself.
pub struct Access<'a> {
    pub config: &'a ConnectionConfig,
    pub password: Option<&'a str>,
    pub tunnel_port: Option<u16>,
    /// The folder chosen in Settings.
    pub tools_dir: Option<&'a Path>,
}

/// Looking runs each candidate, so it is done off the async threads.
async fn locate(name: &'static str, access: &Access<'_>, minimum: u32) -> AppResult<Option<Tool>> {
    let extra = access.tools_dir.map(Path::to_path_buf);
    tokio::task::spawn_blocking(move || {
        find::find_for(name, extra.as_deref(), &find::default_dirs(), minimum)
    })
    .await
    .map_err(|e| AppError::Invalid(e.to_string()))
}

struct PgTools {
    dump: Tool,
    restore: Tool,
    env: Vec<(String, String)>,
}

/// The tools ready to run, or why they cannot be.
async fn pg_tools(pool: &sqlx::PgPool, access: &Access<'_>) -> AppResult<Result<PgTools, String>> {
    // `SHOW` calls no function, so nothing on the search path is run.
    let version: String = sqlx::raw_sql("SHOW server_version_num")
        .fetch_one(pool)
        .await?
        .try_get_unchecked(0)?;
    let server = version.parse::<u32>().unwrap_or_default() / 10_000;
    let dump = locate("pg_dump", access, server).await?;
    if let ToolStatus::Unavailable { reason } = find::status("pg_dump", dump.clone(), Some(server))
    {
        return Ok(Err(reason));
    }
    // The dump's own restore: another install may not read its format.
    let Some((dump, restore)) = dump.and_then(|d| find::beside(&d, "pg_restore").map(|r| (d, r)))
    else {
        return Ok(Err("pg_restore was not found next to pg_dump".into()));
    };
    Ok(tools::postgres::env(
        access.config,
        access.password,
        access.tunnel_port,
        dump.major,
    )
    .map(|env| PgTools { dump, restore, env }))
}

async fn mysqldump(access: &Access<'_>, schema: &str) -> AppResult<Result<Tool, String>> {
    let Some(tool) = locate("mysqldump", access, 0).await? else {
        return Ok(Err("mysqldump was not found".into()));
    };
    // Whether it can connect as safely as the app does.
    let probe = ExportRequest {
        schema: schema.into(),
        contents: Contents::Structure,
        kinds: Default::default(),
        engine: Engine::Tool,
    };
    Ok(tools::mysql::args(
        access.config,
        Path::new(""),
        &probe,
        &[],
        &[],
        &tool,
        access.tunnel_port,
    )
    .map(|_| tool))
}

async fn mysql_notes(pool: &sqlx::MySqlPool, schema: &str) -> AppResult<Vec<String>> {
    let mut notes = mysql::unsupported(pool, schema).await?;
    for column in mysql::float_columns(pool, schema).await? {
        notes.push(format!(
            "the exact value of FLOAT column {column}: mysqldump rounds it (the built-in exporter does not)"
        ));
    }
    Ok(notes)
}

/// Whether the data source's dump tool can be used, and what its script would
/// leave out. `None` for a database that has no such tool.
pub async fn offer(
    db: &Db,
    access: &Access<'_>,
    schema: &str,
) -> AppResult<Option<(ToolStatus, Vec<String>)>> {
    let found = match db {
        Db::Postgres(pool) => {
            let status = match pg_tools(pool, access).await? {
                Ok(t) => find::status("pg_dump", Some(t.dump), None),
                Err(reason) => ToolStatus::Unavailable { reason },
            };
            (status, postgres::tool_notes(pool, schema).await?)
        }
        Db::MySql(pool) => {
            let status = match mysqldump(access, schema).await? {
                Ok(tool) => find::status("mysqldump", Some(tool), None),
                Err(reason) => ToolStatus::Unavailable { reason },
            };
            (status, mysql_notes(pool, schema).await?)
        }
        _ => return Ok(None),
    };
    Ok(Some(found))
}

/// Write the script with the exporter the request names. Returns which it was.
pub async fn run(
    db: &Db,
    access: &Access<'_>,
    req: &ExportRequest,
    out: &mut Output,
) -> AppResult<String> {
    if req.engine == Engine::BuiltIn {
        return crate::transfer::schema_export::export(db, req, out).await;
    }
    let schema = req.schema.as_str();
    match db {
        Db::Postgres(pool) => {
            let t = pg_tools(pool, access).await?.map_err(AppError::Invalid)?;
            let notes = postgres::tool_notes(pool, schema).await?;
            let definers = postgres::definers(pool, schema).await?;
            tools::postgres::export((&t.dump, &t.restore), &t.env, req, out, &notes, &definers)
                .await?;
            Ok(format!("pg_dump {}", t.dump.major))
        }
        Db::MySql(pool) => {
            if req.wants(ObjectKind::Grants) {
                return Err(AppError::Invalid(
                    "mysqldump does not write grants. Use the built-in exporter, or untick Grants and owners.".into(),
                ));
            }
            let tool = mysqldump(access, schema)
                .await?
                .map_err(AppError::Invalid)?;
            mysql::check_client_commands(pool, req).await?;
            let (views, tables) = mysql::names(pool, schema).await?;
            let create = mysql::create_database(pool, schema).await?;
            let routines = mysql::routines(pool, schema).await?;
            let routines: Vec<(String, String)> = routines.into_iter().collect();
            let connection = tools::mysql::Connection {
                config: access.config,
                password: access.password,
                tunnel_port: access.tunnel_port,
            };
            let notes = mysql_notes(pool, schema).await?;
            tools::mysql::export(
                &tool,
                &connection,
                req,
                (&views, &tables),
                &create,
                &notes,
                &routines,
                out,
            )
            .await?;
            Ok(format!("mysqldump {}", tool.major))
        }
        _ => Err(AppError::Invalid(
            "This database has no dump tool; use the built-in exporter".into(),
        )),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/transfer/schema_export/choose.rs"]
mod tests;
