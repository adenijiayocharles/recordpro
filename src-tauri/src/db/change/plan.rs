use super::*;

fn plan_column(
    driver: Driver,
    qt: &str,
    table: &str,
    c: &AddColumn,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    check_name("Column name", &c.name)?;
    check_type(&c.data_type)?;
    let default = c
        .default
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    if let Some(d) = default {
        check_fragment("The default value", d)?;
    }
    if known.has_column(&c.name) {
        return invalid(format!("{table} already has a column named {}", c.name));
    }
    if c.key == ColumnKey::PrimaryKey && known.has_primary_key {
        return invalid(format!("{table} already has a primary key"));
    }
    let check = c.check.as_deref().map(str::trim).filter(|s| !s.is_empty());
    if let Some(e) = check {
        check_fragment("The CHECK expression", e)?;
    }
    let fk = c
        .references
        .as_ref()
        .map(|r| fk_clause(driver, r, known))
        .transpose()?;
    let comment = c.comment.as_deref().filter(|s| !s.is_empty());
    if comment.is_some_and(|s| s.chars().any(|ch| ch == '\0')) {
        return invalid("The comment cannot contain a NUL character");
    }
    let name = q(driver, &c.name);
    let ty = c.data_type.trim();
    let step = |sql: String, label: &str, no_tx: bool| Planned {
        sql,
        label: label.into(),
        change: idx,
        no_transaction: no_tx,
        destructive: false,
    };
    let mut out = Vec::new();

    match driver {
        Driver::Mongodb | Driver::Redis => return Err(crate::db::not_sql()),
        Driver::Postgres => {
            if c.position != Position::Last {
                return invalid("PostgreSQL adds new columns at the end of the table");
            }
            let mut sql = format!("ALTER TABLE {qt} ADD COLUMN {name} {ty}");
            if let Some(d) = default {
                sql.push_str(&format!(" DEFAULT {d}"));
            }
            if c.not_null {
                sql.push_str(" NOT NULL");
            }
            match c.key {
                ColumnKey::PrimaryKey => sql.push_str(" PRIMARY KEY"),
                ColumnKey::Unique => sql.push_str(" UNIQUE"),
                _ => {}
            }
            if let Some(e) = check {
                sql.push_str(&format!(" CHECK ({e})"));
            }
            if let Some(f) = &fk {
                sql.push_str(&format!(" {f}"));
            }
            out.push(step(sql, "ALTER TABLE", false));
            if let Some(text) = comment {
                out.push(step(
                    format!("COMMENT ON COLUMN {qt}.{name} IS {}", literal(driver, text)),
                    "COMMENT",
                    false,
                ));
            }
        }
        Driver::Mysql => {
            let mut sql = format!("ALTER TABLE {qt} ADD COLUMN {name} {ty}");
            if c.not_null {
                sql.push_str(" NOT NULL");
            }
            if let Some(d) = default {
                sql.push_str(&format!(" DEFAULT {d}"));
            }
            if let Some(text) = comment {
                sql.push_str(&format!(" COMMENT {}", literal(driver, text)));
            }
            if let Some(e) = check {
                sql.push_str(&format!(" CHECK ({e})"));
            }
            match &c.position {
                Position::Last => {}
                Position::First => sql.push_str(" FIRST"),
                Position::After(col) => {
                    if !known.has_column(col) {
                        return invalid(format!("There is no column {col} to place it after"));
                    }
                    sql.push_str(&format!(" AFTER {}", q(driver, col)));
                }
            }
            match c.key {
                ColumnKey::PrimaryKey => sql.push_str(&format!(", ADD PRIMARY KEY ({name})")),
                ColumnKey::Unique => sql.push_str(&format!(", ADD UNIQUE KEY ({name})")),
                ColumnKey::Index => sql.push_str(&format!(", ADD INDEX ({name})")),
                ColumnKey::None => {}
            }
            // MySQL ignores REFERENCES written inside a column definition, so it is a separate clause.
            if let Some(f) = &fk {
                sql.push_str(&format!(", ADD FOREIGN KEY ({name}) {f}"));
            }
            out.push(step(sql, "ALTER TABLE", false));
        }
        Driver::Sqlite => {
            if c.position != Position::Last {
                return invalid("SQLite adds new columns at the end of the table");
            }
            if comment.is_some() {
                return invalid("SQLite has no column comments");
            }
            if c.key == ColumnKey::PrimaryKey {
                return invalid("SQLite cannot add a primary key column to an existing table");
            }
            if c.not_null && default.is_none_or(|d| d.eq_ignore_ascii_case("null")) {
                return invalid(
                    "SQLite only adds a NOT NULL column when it has a default that is not NULL",
                );
            }
            let mut sql = format!("ALTER TABLE {qt} ADD COLUMN {name} {ty}");
            if c.not_null {
                sql.push_str(" NOT NULL");
            }
            if let Some(d) = default {
                sql.push_str(&format!(" DEFAULT {d}"));
            }
            if let Some(e) = check {
                sql.push_str(&format!(" CHECK ({e})"));
            }
            if let Some(f) = &fk {
                sql.push_str(&format!(" {f}"));
            }
            out.push(step(sql, "ALTER TABLE", false));
        }
    }

    // Keys the dialect cannot write inside ADD COLUMN become an index of their own.
    let separate = match (driver, c.key) {
        (Driver::Postgres, ColumnKey::Index) => Some(("idx", false)),
        (Driver::Sqlite, ColumnKey::Index) => Some(("idx", false)),
        (Driver::Sqlite, ColumnKey::Unique) => Some(("key", true)),
        _ => None,
    };
    if let Some((suffix, unique)) = separate {
        let ix = format!("{table}_{}_{suffix}", c.name);
        if known.has_index(&ix) {
            return invalid(format!("An index named {ix} already exists"));
        }
        let sql = format!(
            "CREATE {}INDEX {} ON {qt} ({name})",
            if unique { "UNIQUE " } else { "" },
            q(driver, &ix)
        );
        out.push(step(sql, "CREATE INDEX", false));
        known.add_index(ix, vec![c.name.clone()]);
    }

    known.columns.push(c.name.clone());
    if c.key == ColumnKey::PrimaryKey {
        known.has_primary_key = true;
    }
    Ok(out)
}

const ACTIONS: [&str; 5] = [
    "NO ACTION",
    "RESTRICT",
    "CASCADE",
    "SET NULL",
    "SET DEFAULT",
];

/// `REFERENCES schema.table (column) ON DELETE ...`, after checking the target exists.
fn fk_clause(driver: Driver, r: &Reference, known: &Known) -> AppResult<String> {
    check_name("Referenced table", &r.table)?;
    let schema = r.schema.as_deref().filter(|_| driver != Driver::Sqlite);
    let key = ref_key(driver, schema, &known.schema, &r.table);
    let Some(columns) = known.refs.get(&key) else {
        return invalid(format!("There is no table {} to point at", r.table));
    };
    if !columns.iter().any(|c| known.same(c, &r.column)) {
        return invalid(format!("{} has no column {}", r.table, r.column));
    }
    let target = qualified(driver, schema.unwrap_or(&known.schema), &r.table);
    let mut out = format!("REFERENCES {target} ({})", q(driver, &r.column));
    for (label, value) in [("ON DELETE", &r.on_delete), ("ON UPDATE", &r.on_update)] {
        if let Some(v) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            let v = v.to_ascii_uppercase();
            if !ACTIONS.contains(&v.as_str()) {
                return invalid(format!("{v} is not a foreign key action"));
            }
            if v == "NO ACTION" {
                continue; // the default
            }
            out.push_str(&format!(" {label} {v}"));
        }
    }
    Ok(out)
}

fn destructive(idx: usize, label: &str, sql: String) -> Vec<Planned> {
    vec![Planned {
        sql,
        label: label.into(),
        change: idx,
        no_transaction: false,
        destructive: true,
    }]
}

fn plan_drop_column(
    driver: Driver,
    qt: &str,
    name: &str,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    if !known.has_column(name) {
        return invalid(format!("There is no column {name} to drop"));
    }
    if let Some(ix) = known
        .indexes
        .iter()
        .find(|i| i.columns.iter().any(|c| known.same(c, name)))
    {
        return invalid(format!(
            "Index {} uses column {name}. Drop the index first.",
            ix.name
        ));
    }
    let keep: Vec<String> = known
        .columns
        .iter()
        .filter(|c| !known.same(c, name))
        .cloned()
        .collect();
    if keep.is_empty() {
        return invalid("A table needs at least one column");
    }
    known.columns = keep;
    Ok(destructive(
        idx,
        "ALTER TABLE",
        format!("ALTER TABLE {qt} DROP COLUMN {}", q(driver, name)),
    ))
}

fn plan_drop_index(
    driver: Driver,
    schema: &str,
    qt: &str,
    name: &str,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    let Some(pos) = known.indexes.iter().position(|i| known.same(&i.name, name)) else {
        return invalid(format!("There is no index {name} to drop"));
    };
    if known.indexes[pos].primary {
        return invalid("The primary key cannot be dropped here");
    }
    known.indexes.remove(pos);
    let sql = match driver {
        Driver::Postgres => format!("DROP INDEX {}.{}", q(driver, schema), q(driver, name)),
        Driver::Mysql => format!("DROP INDEX {} ON {qt}", q(driver, name)),
        Driver::Sqlite => format!("DROP INDEX {}", q(driver, name)),
        Driver::Mongodb | Driver::Redis => return Err(crate::db::not_sql()),
    };
    Ok(destructive(idx, "DROP INDEX", sql))
}

fn plan_rename(
    driver: Driver,
    qt: &str,
    from: &str,
    to: &str,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    check_name("New column name", to)?;
    if !known.has_column(from) {
        return invalid(format!("There is no column {from} to rename"));
    }
    if known.has_column(to) && !known.same(from, to) {
        return invalid(format!("There is already a column named {to}"));
    }
    if from == to {
        return invalid("The new name is the same as the old one");
    }
    let same = |a: &String| known.same(a, from);
    let renamed: Vec<String> = known
        .columns
        .iter()
        .map(|c| if same(c) { to.to_string() } else { c.clone() })
        .collect();
    let indexes: Vec<Vec<String>> = known
        .indexes
        .iter()
        .map(|i| {
            i.columns
                .iter()
                .map(|c| if same(c) { to.to_string() } else { c.clone() })
                .collect()
        })
        .collect();
    known.columns = renamed;
    for (i, cols) in known.indexes.iter_mut().zip(indexes) {
        i.columns = cols;
    }
    Ok(vec![Planned {
        sql: format!(
            "ALTER TABLE {qt} RENAME COLUMN {} TO {}",
            q(driver, from),
            q(driver, to)
        ),
        label: "ALTER TABLE".into(),
        change: idx,
        no_transaction: false,
        // Queries and code that use the old name stop working, so it is confirmed too.
        destructive: true,
    }])
}

fn plan_type(
    driver: Driver,
    qt: &str,
    name: &str,
    ty: &str,
    using: Option<&str>,
    known: &Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    if driver != Driver::Postgres {
        return invalid(
            "Changing a column's type is only available for PostgreSQL. MySQL would need the whole column definition restated, and SQLite cannot do it.",
        );
    }
    check_type(ty)?;
    if !known.has_column(name) {
        return invalid(format!("There is no column {name} to change"));
    }
    let using = using.map(str::trim).filter(|u| !u.is_empty());
    if let Some(u) = using {
        check_fragment("The USING expression", u)?;
    }
    let mut sql = format!(
        "ALTER TABLE {qt} ALTER COLUMN {} TYPE {}",
        q(driver, name),
        ty.trim()
    );
    if let Some(u) = using {
        sql.push_str(&format!(" USING {u}"));
    }
    Ok(destructive(idx, "ALTER TABLE", sql))
}

fn plan_index(
    driver: Driver,
    qt: &str,
    ix: &AddIndex,
    known: &mut Known,
    idx: usize,
) -> AppResult<Vec<Planned>> {
    check_name("Index name", &ix.name)?;
    if ix.columns.is_empty() {
        return invalid("Pick at least one column for the index");
    }
    if known.has_index(&ix.name) {
        return invalid(format!("An index named {} already exists", ix.name));
    }
    let mut cols = Vec::new();
    for (n, col) in ix.columns.iter().enumerate() {
        if ix.columns[..n].iter().any(|c| known.same(c, col)) {
            return invalid(format!("Column {col} is listed twice"));
        }
        if !known.has_column(col) {
            return invalid(format!("There is no column {col} in this table"));
        }
        let mut part = q(driver, col);
        if ix.descending {
            part.push_str(" DESC");
        }
        if driver == Driver::Postgres {
            // The defaults are NULLS LAST for ascending and NULLS FIRST for descending.
            if let Some(first) = ix.nulls_first
                && first != ix.descending
            {
                part.push_str(if first { " NULLS FIRST" } else { " NULLS LAST" });
            }
        }
        cols.push(part);
    }
    let partial = ix
        .partial
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(p) = partial {
        check_fragment("The index condition", p)?;
    }
    let method = ix
        .method
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_ascii_lowercase);
    let name = q(driver, &ix.name);
    let unique = if ix.unique { "UNIQUE " } else { "" };

    let (sql, no_tx) = match driver {
        Driver::Mongodb | Driver::Redis => return Err(crate::db::not_sql()),
        Driver::Postgres => {
            if let Some(m) = &method
                && !["btree", "hash", "gin", "gist", "brin", "spgist"].contains(&m.as_str())
            {
                return invalid(format!("{m} is not a PostgreSQL index method"));
            }
            let mut s = format!("CREATE {unique}INDEX ");
            if ix.concurrently {
                s.push_str("CONCURRENTLY ");
            }
            if ix.if_not_exists {
                s.push_str("IF NOT EXISTS ");
            }
            s.push_str(&format!("{name} ON {qt}"));
            if let Some(m) = &method {
                s.push_str(&format!(" USING {m}"));
            }
            s.push_str(&format!(" ({})", cols.join(", ")));
            if let Some(p) = partial {
                s.push_str(&format!(" WHERE {p}"));
            }
            (s, ix.concurrently)
        }
        Driver::Mysql => {
            if partial.is_some() {
                return invalid("MySQL does not support partial indexes");
            }
            if ix.concurrently || ix.if_not_exists {
                return invalid("MySQL does not support CONCURRENTLY or IF NOT EXISTS on indexes");
            }
            let mut s = format!("CREATE {unique}INDEX {name} ON {qt} ({})", cols.join(", "));
            if let Some(m) = &method {
                if !["btree", "hash"].contains(&m.as_str()) {
                    return invalid(format!("{m} is not a MySQL index method"));
                }
                s.push_str(&format!(" USING {}", m.to_ascii_uppercase()));
            }
            (s, false)
        }
        Driver::Sqlite => {
            if ix.concurrently {
                return invalid("SQLite does not support CONCURRENTLY");
            }
            if method.as_deref().is_some_and(|m| m != "btree") {
                return invalid("SQLite only has btree indexes");
            }
            let mut s = format!("CREATE {unique}INDEX ");
            if ix.if_not_exists {
                s.push_str("IF NOT EXISTS ");
            }
            s.push_str(&format!("{name} ON {qt} ({})", cols.join(", ")));
            if let Some(p) = partial {
                s.push_str(&format!(" WHERE {p}"));
            }
            (s, false)
        }
    };
    known.add_index(ix.name.clone(), ix.columns.clone());
    Ok(vec![Planned {
        sql,
        label: "CREATE INDEX".into(),
        change: idx,
        no_transaction: no_tx,
        destructive: false,
    }])
}

/// The statements for `changes`, in order. Each change is checked against the
/// table as it stands plus the changes before it, so an index may use a column
/// added just above it.
pub fn plan(
    driver: Driver,
    schema: &str,
    table: &str,
    existing: &TableDetail,
    changes: &[Change],
    refs: &RefColumns,
) -> AppResult<Vec<Planned>> {
    let mut refs = refs.clone();
    refs.insert(
        ref_key(driver, Some(schema), schema, table),
        existing.columns.iter().map(|c| c.name.clone()).collect(),
    );
    if changes.iter().any(is_table_action) {
        let [change] = changes else {
            return invalid("Rename, truncate and drop are each done on their own");
        };
        return plan_table_action(driver, schema, table, existing, change);
    }
    if existing.kind == crate::db::TableKind::View {
        return invalid("Views cannot be changed here");
    }
    let mut known = Known {
        driver,
        columns: existing.columns.iter().map(|c| c.name.clone()).collect(),
        indexes: existing
            .indexes
            .iter()
            .map(|i| KnownIndex {
                name: i.name.clone(),
                columns: i.columns.clone(),
                primary: i.primary,
            })
            .collect(),
        refs,
        schema: schema.to_string(),
        has_primary_key: existing.indexes.iter().any(|i| i.primary)
            || existing
                .columns
                .iter()
                .any(|c| c.keys.iter().any(|k| k == "PK")),
    };
    let qt = qualified(driver, schema, table);
    let mut out = Vec::new();
    for (i, change) in changes.iter().enumerate() {
        let steps = match change {
            Change::AddColumn(c) => plan_column(driver, &qt, table, c, &mut known, i),
            Change::AddIndex(ix) => plan_index(driver, &qt, ix, &mut known, i),
            Change::DropColumn { name } => plan_drop_column(driver, &qt, name, &mut known, i),
            Change::DropIndex { name } => plan_drop_index(driver, schema, &qt, name, &mut known, i),
            Change::RenameColumn { from, to } => plan_rename(driver, &qt, from, to, &mut known, i),
            Change::SetType {
                name,
                data_type,
                using,
            } => plan_type(driver, &qt, name, data_type, using.as_deref(), &known, i),
            Change::RenameTable { .. } | Change::TruncateTable | Change::DropTable => {
                unreachable!("table actions are planned above")
            }
        }
        .map_err(|e| AppError::Invalid(format!("Change {}: {e}", i + 1)))?;
        out.extend(steps);
    }
    Ok(out)
}

fn is_table_action(c: &Change) -> bool {
    matches!(
        c,
        Change::RenameTable { .. } | Change::TruncateTable | Change::DropTable
    )
}

fn plan_table_action(
    driver: Driver,
    schema: &str,
    table: &str,
    existing: &TableDetail,
    change: &Change,
) -> AppResult<Vec<Planned>> {
    if matches!(driver, Driver::Mongodb | Driver::Redis) {
        return Err(crate::db::not_sql());
    }
    let view = existing.kind == crate::db::TableKind::View;
    let qt = qualified(driver, schema, table);
    let (label, sql) = match change {
        Change::DropTable if existing.object == ObjectType::MaterializedView => (
            "DROP MATERIALIZED VIEW",
            format!("DROP MATERIALIZED VIEW {qt}"),
        ),
        Change::DropTable if existing.object == ObjectType::ForeignTable => {
            ("DROP FOREIGN TABLE", format!("DROP FOREIGN TABLE {qt}"))
        }
        Change::DropTable if view => ("DROP VIEW", format!("DROP VIEW {qt}")),
        _ if view => return invalid("A view can only be dropped here"),
        Change::DropTable => ("DROP TABLE", format!("DROP TABLE {qt}")),
        Change::TruncateTable if driver == Driver::Sqlite => {
            ("DELETE", format!("DELETE FROM {qt}"))
        }
        Change::TruncateTable => ("TRUNCATE", format!("TRUNCATE TABLE {qt}")),
        Change::RenameTable { to } => {
            check_name("New table name", to)?;
            // MySQL takes a schema on the new name; the others keep the table where it is.
            if driver == Driver::Mysql {
                let target = qualified(driver, schema, to);
                ("RENAME TABLE", format!("RENAME TABLE {qt} TO {target}"))
            } else {
                let target = q(driver, to);
                (
                    "ALTER TABLE",
                    format!("ALTER TABLE {qt} RENAME TO {target}"),
                )
            }
        }
        _ => return invalid("This is not a table action"),
    };
    Ok(destructive(0, label, sql))
}

/// Whether `from` may be renamed to `to`, given the tables and views already in the schema.
pub fn check_rename_target(
    driver: Driver,
    from: &str,
    to: &str,
    siblings: &[String],
    exact_names: bool,
) -> AppResult<()> {
    check_name("New table name", to)?;
    // PostgreSQL cuts a longer name short and only says so in a notice nobody sees.
    if driver == Driver::Postgres && to.len() > 63 {
        return invalid("PostgreSQL names can be at most 63 bytes long");
    }
    let same = |a: &str, b: &str| {
        if exact_names {
            a == b
        } else {
            a.eq_ignore_ascii_case(b)
        }
    };
    if same(from, to) {
        return invalid("The new name is the same as the old one");
    }
    if siblings.iter().any(|s| same(s, to)) {
        return invalid(format!("There is already a table or view named {to}"));
    }
    Ok(())
}
