use super::*;

// ---- schema tools (read-only) ----

/// Types this database defines itself, for the column type list.
#[tauri::command]
pub async fn list_column_types(id: String, state: State<'_, AppState>) -> AppResult<Vec<String>> {
    state.conns.get(&id).await?.db.custom_types().await
}

/// The tables of one of MySQL's own databases, asked for when it is opened.
#[tauri::command]
pub async fn system_schema(
    id: String,
    name: String,
    state: State<'_, AppState>,
) -> AppResult<SchemaInfo> {
    state.conns.get(&id).await?.db.system_schema(&name).await
}

/// Roles, extensions and the like, asked for when the Explorer folder is opened.
#[tauri::command]
pub async fn server_objects(id: String, state: State<'_, AppState>) -> AppResult<Vec<ServerGroup>> {
    state.conns.get(&id).await?.db.server_objects().await
}

#[tauri::command]
pub async fn table_detail(
    id: String,
    schema: String,
    table: String,
    state: State<'_, AppState>,
) -> AppResult<TableDetail> {
    state
        .conns
        .get(&id)
        .await?
        .db
        .table_detail(&schema, &table)
        .await
}

#[tauri::command]
pub async fn table_ddl(
    id: String,
    schema: String,
    table: String,
    options: Option<DdlOptions>,
    state: State<'_, AppState>,
) -> AppResult<String> {
    state
        .conns
        .get(&id)
        .await?
        .db
        .table_ddl(&schema, &table, options.unwrap_or_default())
        .await
}

#[tauri::command]
pub async fn schema_relations(
    id: String,
    schema: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<ForeignKey>> {
    state.conns.get(&id).await?.db.relations(&schema).await
}

#[tauri::command]
pub async fn explain_query(
    id: String,
    sql: String,
    analyze: bool,
    state: State<'_, AppState>,
) -> AppResult<Plan> {
    state.conns.get(&id).await?.db.explain(&sql, analyze).await
}

/// The SQL for pending structure changes, written and checked by the backend.
#[tauri::command]
pub async fn preview_changes(
    id: String,
    schema: String,
    table: String,
    changes: Vec<Change>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    plan_changes(&conn, &schema, &table, &changes).await
}

/// Look up what the changes depend on (the table, and tables a new foreign key
/// points at), then plan.
async fn plan_changes(
    conn: &crate::connection::state::OpenConn,
    schema: &str,
    table: &str,
    changes: &[Change],
) -> AppResult<Vec<Planned>> {
    let existing = conn.db.table_detail(schema, table).await?;
    let driver = conn.config.driver;
    let mut refs = change::RefColumns::new();
    for (s, t) in change::referenced_tables(driver, schema, changes) {
        if t == table && s == schema {
            continue;
        }
        // A missing table is reported by the planner, so a failed lookup is not fatal here.
        if let Ok(d) = conn.db.table_detail(&s, &t).await {
            refs.insert(
                change::ref_key(driver, Some(&s), schema, &t),
                d.columns.into_iter().map(|c| c.name).collect(),
            );
        }
    }
    for c in changes {
        if let Change::RenameTable { to } = c {
            let siblings = tables_in(conn, schema).await?;
            let exact = conn.db.exact_table_names().await?;
            change::check_rename_target(driver, table, to, &siblings, exact)?;
        }
    }
    change::plan(driver, schema, table, &existing, changes, &refs)
}

/// Runs pending structure changes. The statements are written again here from
/// the structured changes; no SQL text from the front end is executed.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn apply_changes(
    id: String,
    schema: String,
    table: String,
    changes: Vec<Change>,
    one_transaction: bool,
    confirm_destructive: bool,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let planned = plan_changes(&conn, &schema, &table, &changes).await?;
    if planned.is_empty() {
        return Err(AppError::Invalid("There is nothing to apply".into()));
    }
    if planned.iter().any(|p| p.destructive) && !confirm_destructive {
        return Err(AppError::Invalid(
            "These changes drop or rename something, or convert data, and need to be confirmed first".into(),
        ));
    }
    conn.db.apply_planned(&planned, one_transaction).await
}

/// The tables and views already in `schema`, after checking the schema exists.
async fn tables_in(
    conn: &crate::connection::state::OpenConn,
    schema: &str,
) -> AppResult<Vec<String>> {
    let all = conn.db.schema().await?;
    match all.schemas.iter().find(|s| s.name == schema) {
        Some(s) => Ok(s.tables.iter().map(|t| t.name.clone()).collect()),
        None => Err(AppError::Invalid(format!(
            "There is no schema named {schema}"
        ))),
    }
}

/// The SQL that would create a new table, written and checked by the backend.
#[tauri::command]
pub async fn preview_new_table(
    id: String,
    schema: String,
    table: change::NewTable,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    let existing = tables_in(&conn, &schema).await?;
    change::plan_create_table(conn.config.driver, &schema, &table, &existing)
}

/// Creates a table. The statements are written again here from the structured
/// description; no SQL text from the front end is executed.
#[tauri::command]
pub async fn create_table(
    id: String,
    schema: String,
    table: change::NewTable,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let existing = tables_in(&conn, &schema).await?;
    let planned = change::plan_create_table(conn.config.driver, &schema, &table, &existing)?;
    conn.db.apply_planned(&planned, true).await
}

/// The SQL that would create a view, written and checked by the backend.
#[tauri::command]
pub async fn preview_new_view(
    id: String,
    schema: String,
    view: change::NewView,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    let existing = tables_in(&conn, &schema).await?;
    change::plan_create_view(conn.config.driver, &schema, &view, &existing)
}

/// Creates a view. The statement is written again here around the query.
#[tauri::command]
pub async fn create_view(
    id: String,
    schema: String,
    view: change::NewView,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let existing = tables_in(&conn, &schema).await?;
    let planned = change::plan_create_view(conn.config.driver, &schema, &view, &existing)?;
    conn.db.apply_planned(&planned, true).await
}

async fn planned_schema(
    conn: &crate::connection::state::OpenConn,
    name: &str,
    encoding: &change::Encoding,
) -> AppResult<Vec<Planned>> {
    let existing: Vec<String> = conn
        .db
        .schema()
        .await?
        .schemas
        .into_iter()
        .map(|s| s.name)
        .collect();
    let named = !conn.config.database.trim().is_empty();
    let known = conn.db.charsets().await?;
    change::plan_create_schema(conn.config.driver, name, &existing, named, encoding, &known)
}

/// The character sets to choose from for a new MySQL database.
#[tauri::command]
pub async fn list_charsets(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<change::Charset>> {
    state.conns.get(&id).await?.db.charsets().await
}

/// The SQL that would create a schema, written and checked by the backend.
#[tauri::command]
pub async fn preview_new_schema(
    id: String,
    name: String,
    encoding: change::Encoding,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    planned_schema(&conn, &name, &encoding).await
}

#[tauri::command]
pub async fn create_schema(
    id: String,
    name: String,
    encoding: change::Encoding,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let planned = planned_schema(&conn, &name, &encoding).await?;
    conn.db.apply_planned(&planned, true).await
}

async fn planned_drop(
    conn: &crate::connection::state::OpenConn,
    name: &str,
    cascade: bool,
) -> AppResult<Vec<Planned>> {
    let existing: Vec<String> = conn
        .db
        .schema()
        .await?
        .schemas
        .into_iter()
        .map(|s| s.name)
        .collect();
    let named = !conn.config.database.trim().is_empty();
    change::plan_drop_schema(conn.config.driver, name, &existing, named, cascade)
}

/// The SQL that would drop a schema, written and checked by the backend.
#[tauri::command]
pub async fn preview_drop_schema(
    id: String,
    name: String,
    cascade: bool,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    planned_drop(&conn, &name, cascade).await
}

#[tauri::command]
pub async fn drop_schema(
    id: String,
    name: String,
    cascade: bool,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let planned = planned_drop(&conn, &name, cascade).await?;
    conn.db.apply_planned(&planned, true).await
}

/// The SQL for pending row edits.
#[tauri::command]
pub async fn preview_edits(
    id: String,
    schema: String,
    table: String,
    edits: Vec<RowEdit>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Planned>> {
    let conn = state.conns.get(&id).await?;
    let existing = conn.db.table_detail(&schema, &table).await?;
    edit::plan_edits(conn.config.driver, &schema, &table, &existing, &edits)
}

/// Runs pending row edits, written again here from the structured edits.
#[tauri::command]
pub async fn apply_edits(
    id: String,
    schema: String,
    table: String,
    edits: Vec<RowEdit>,
    one_transaction: bool,
    confirmed: bool,
    state: State<'_, AppState>,
) -> AppResult<ApplyReport> {
    let conn = state.conns.get(&id).await?;
    conn.may_change(confirmed)?;
    if conn.config.advanced.read_only {
        return Err(AppError::Invalid("This data source is read-only".into()));
    }
    let existing = conn.db.table_detail(&schema, &table).await?;
    let planned = edit::plan_edits(conn.config.driver, &schema, &table, &existing, &edits)?;
    if planned.is_empty() {
        return Err(AppError::Invalid("There is nothing to apply".into()));
    }
    conn.db.apply_planned(&planned, one_transaction).await
}

/// The row each update or delete would touch, as it is now ("show affected rows first").
#[derive(serde::Serialize)]
pub struct CurrentRow {
    pub columns: Vec<String>,
    pub row: Option<Vec<serde_json::Value>>,
}

#[tauri::command]
pub async fn edit_current_rows(
    id: String,
    schema: String,
    table: String,
    edits: Vec<RowEdit>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Option<CurrentRow>>> {
    let conn = state.conns.get(&id).await?;
    let existing = conn.db.table_detail(&schema, &table).await?;
    let queries =
        edit::current_row_queries(conn.config.driver, &schema, &table, &existing, &edits)?;
    let mut out = Vec::new();
    for q in queries {
        out.push(match q {
            None => None,
            Some(sql) => match conn.db.run(&sql, 2).await {
                QueryRun::Ok { result } => Some(CurrentRow {
                    columns: result.columns.into_iter().map(|c| c.name).collect(),
                    row: result.rows.into_iter().next(),
                }),
                QueryRun::Error { error } => return Err(AppError::Invalid(error.message)),
            },
        });
    }
    Ok(out)
}
