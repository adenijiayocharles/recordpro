use super::*;

// ---- data compare ----

const MAX_COMPARE_ROWS: usize = 100_000;
/// Differences sent to the front end; the counts and the scripts cover all of them.
const MAX_DIFF_ROWS: usize = 1000;

#[derive(Deserialize)]
pub struct Side {
    pub id: String,
    pub schema: String,
    pub table: String,
}

#[derive(Serialize)]
pub struct CompareResult {
    pub columns: Vec<String>,
    pub left_only_columns: Vec<String>,
    pub right_only_columns: Vec<String>,
    pub left_rows: usize,
    pub right_rows: usize,
    pub identical: usize,
    pub changed: usize,
    pub only_left: usize,
    pub only_right: usize,
    /// The first differences, changed rows first.
    pub rows: Vec<DiffRow>,
    pub shown: usize,
    /// Makes the right table match the left one.
    pub left_to_right: Script,
    /// Makes the left table match the right one.
    pub right_to_left: Script,
    pub elapsed_ms: u64,
}

/// Every row of a table, read by one statement, so that a table being written to
/// is seen as it was at one moment.
async fn load_rows(
    conn: &OpenConn,
    schema: &str,
    table: &str,
    most: usize,
) -> AppResult<(Vec<String>, Vec<Vec<serde_json::Value>>)> {
    let detail = conn.db.table_detail(schema, table).await?;
    let columns: Vec<String> = detail.columns.iter().map(|c| c.name.clone()).collect();
    let too_many = || {
        AppError::Invalid(format!(
            "{table} has more than {most} rows, which is too many to compare here"
        ))
    };
    // Counted first, so an oversized table is refused without being read.
    let counted = conn.db.page(schema, table, None, 0, 1, None, None).await?;
    if counted.total > most as i64 {
        return Err(too_many());
    }
    let mut rows = Vec::new();
    conn.db
        .stream_table(schema, table, 1000, &mut |chunk| {
            rows.extend_from_slice(chunk);
            // Rows may have arrived since the count.
            if rows.len() > most {
                return Err(too_many());
            }
            Ok(())
        })
        .await?;
    Ok((columns, rows))
}

async fn load_side(
    state: &AppState,
    side: &Side,
) -> AppResult<(Vec<String>, Vec<Vec<serde_json::Value>>, Driver)> {
    let conn = state.conns.get(&side.id).await?;
    let (columns, rows) = load_rows(&conn, &side.schema, &side.table, MAX_COMPARE_ROWS).await?;
    Ok((columns, rows, conn.config.driver))
}

/// Compare two tables, on one data source or two. Nothing is changed: the
/// sync scripts are text for the user to read and run themselves.
#[tauri::command]
pub async fn compare_tables(
    left: Side,
    right: Side,
    key: Vec<String>,
    left_name: String,
    right_name: String,
    state: State<'_, AppState>,
) -> AppResult<CompareResult> {
    let started = std::time::Instant::now();
    let (lc, lrows, ldriver) = load_side(&state, &left).await?;
    let (rc, rrows, rdriver) = load_side(&state, &right).await?;
    // Matching and writing the scripts is a lot of CPU for large tables.
    blocking(move || {
        let sides = (left, right, key, left_name, right_name);
        let loaded = (lc, lrows, ldriver, rc, rrows, rdriver);
        report(sides, loaded, started)
    })
    .await
}

type Sides = (Side, Side, Vec<String>, String, String);
type Loaded = (
    Vec<String>,
    Vec<Vec<serde_json::Value>>,
    Driver,
    Vec<String>,
    Vec<Vec<serde_json::Value>>,
    Driver,
);

fn report(
    (left, right, key, left_name, right_name): Sides,
    (lc, lrows, ldriver, rc, rrows, rdriver): Loaded,
    started: std::time::Instant,
) -> AppResult<CompareResult> {
    let diff: Diff = compare::compare(
        compare::Table {
            columns: &lc,
            rows: &lrows,
        },
        compare::Table {
            columns: &rc,
            rows: &rrows,
        },
        &key,
    )?;
    let count = |k: DiffKind| diff.rows.iter().filter(|r| r.kind == k).count();
    let (changed, only_left, only_right) = (
        count(DiffKind::Changed),
        count(DiffKind::OnlyLeft),
        count(DiffKind::OnlyRight),
    );
    let script = |driver: Driver, side: &Side, target: Target, label: String| {
        compare::sync_script(
            &diff,
            &key,
            driver,
            &crate::db::quote::qualified(driver, &side.schema, &side.table),
            target,
            &label,
        )
    };
    let left_to_right = script(
        rdriver,
        &right,
        Target::Right,
        format!("Make {right_name} match {left_name}"),
    );
    let right_to_left = script(
        ldriver,
        &left,
        Target::Left,
        format!("Make {left_name} match {right_name}"),
    );
    let mut rows = diff.rows.clone();
    rows.sort_by_key(|r| match r.kind {
        DiffKind::Changed => 0,
        DiffKind::OnlyLeft => 1,
        DiffKind::OnlyRight => 2,
    });
    let shown = rows.len().min(MAX_DIFF_ROWS);
    rows.truncate(shown);
    compare::cut_for_window(&mut rows, crate::db::MAX_RESULT_BYTES);
    Ok(CompareResult {
        columns: diff.columns,
        left_only_columns: diff.left_only_columns,
        right_only_columns: diff.right_only_columns,
        left_rows: lrows.len(),
        right_rows: rrows.len(),
        identical: diff.identical,
        changed,
        only_left,
        only_right,
        rows,
        shown,
        left_to_right,
        right_to_left,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/commands/data_compare.rs"]
mod tests;
