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

async fn load_side(
    state: &AppState,
    side: &Side,
    key: &[String],
) -> AppResult<(Vec<String>, Vec<Vec<serde_json::Value>>, Driver)> {
    let conn = state.conns.get(&side.id).await?;
    let detail = conn.db.table_detail(&side.schema, &side.table).await?;
    let columns: Vec<String> = detail.columns.iter().map(|c| c.name.clone()).collect();
    // Sorted on the key so that paging neither skips nor repeats a row.
    let sort = key
        .first()
        .and_then(|k| columns.iter().find(|c| c.eq_ignore_ascii_case(k)))
        .map(|column| Sort {
            column: column.clone(),
            dir: crate::db::SortDir::Asc,
        });
    let mut rows = Vec::new();
    // Counting the table once is enough; every later page reuses that count.
    let mut counted = None;
    loop {
        let page = conn
            .db
            .page(
                &side.schema,
                &side.table,
                sort.as_ref(),
                rows.len() as i64,
                crate::db::MAX_PAGE_SIZE,
                counted,
                None,
            )
            .await?;
        counted = Some(page.total);
        if page.rows.is_empty() {
            break;
        }
        rows.extend(page.rows);
        if rows.len() > MAX_COMPARE_ROWS {
            return Err(AppError::Invalid(format!(
                "{} has more than {MAX_COMPARE_ROWS} rows, which is too many to compare here",
                side.table
            )));
        }
        if rows.len() as i64 >= page.total {
            break;
        }
    }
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
    let (lc, lrows, ldriver) = load_side(&state, &left, &key).await?;
    let (rc, rrows, rdriver) = load_side(&state, &right, &key).await?;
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
