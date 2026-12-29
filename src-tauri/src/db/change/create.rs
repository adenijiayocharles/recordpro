//! `CREATE TABLE` from a structured description. Like the other changes, the
//! front end sends names and options, never statement text; the SQL is written
//! here, per dialect, after checking every name and free-text field.

use super::*;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct NewColumn {
    pub name: String,
    pub data_type: String,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub not_null: bool,
    /// Several columns marked make one composite primary key, in this order.
    #[serde(default)]
    pub primary_key: bool,
    #[serde(default)]
    pub unique: bool,
    /// MySQL only. PostgreSQL has serial types, SQLite's `INTEGER PRIMARY KEY` counts by itself.
    #[serde(default)]
    pub auto_increment: bool,
    #[serde(default)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct NewTable {
    pub name: String,
    pub columns: Vec<NewColumn>,
    #[serde(default)]
    pub comment: Option<String>,
}

pub const MAX_NEW_COLUMNS: usize = 500;

fn same(driver: Driver, a: &str, b: &str) -> bool {
    if driver == Driver::Postgres {
        a == b
    } else {
        a.eq_ignore_ascii_case(b)
    }
}

fn comment_of(what: &str, c: &Option<String>) -> AppResult<Option<String>> {
    match c.as_deref().filter(|s| !s.is_empty()) {
        Some(s) if s.contains('\0') => invalid(format!("{what} cannot contain a NUL character")),
        Some(s) => Ok(Some(s.to_string())),
        None => Ok(None),
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct NewView {
    pub name: String,
    /// The `SELECT` behind the view, as typed.
    pub query: String,
}

/// `CREATE VIEW` around a query the person wrote. It must be one statement that reads.
pub fn plan_create_view(
    driver: Driver,
    schema: &str,
    v: &NewView,
    existing: &[String],
) -> AppResult<Vec<Planned>> {
    if matches!(driver, Driver::Mongodb | Driver::Redis) {
        return Err(crate::db::not_sql());
    }
    check_not_system(driver, schema)?;
    check_name("View name", &v.name)?;
    check_length(driver, &v.name)?;
    if existing.iter().any(|e| same(driver, e, &v.name)) {
        return invalid(format!("There is already a table or view named {}", v.name));
    }
    if !crate::db::detail::is_single_statement(&v.query) {
        return invalid("The query must be one statement, with no ';' inside it, even in quotes");
    }
    let query = v.query.trim();
    let query = query.strip_suffix(';').unwrap_or(query).trim_end();
    if !matches!(
        crate::db::detail::leading_keyword(query).as_str(),
        "SELECT" | "WITH"
    ) {
        return invalid("A view is made from a SELECT query");
    }
    Ok(vec![Planned {
        sql: format!(
            "CREATE VIEW {} AS\n{query}",
            qualified(driver, schema, &v.name)
        ),
        label: "CREATE VIEW".into(),
        change: 0,
        no_transaction: false,
        guard: None,
        destructive: false,
    }])
}

/// A new MySQL database's encoding. Neither set leaves it to the server.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Encoding {
    pub charset: Option<String>,
    pub collation: Option<String>,
}

/// A character set the server has, with the collations that go with it.
#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
pub struct Charset {
    pub name: String,
    pub default_collation: String,
    pub collations: Vec<String>,
}

/// The `CHARACTER SET … COLLATE …` tail. Only names the server listed are written.
fn encoding_clause(driver: Driver, e: &Encoding, known: &[Charset]) -> AppResult<String> {
    if e.charset.is_none() && e.collation.is_none() {
        return Ok(String::new());
    }
    if driver != Driver::Mysql {
        return invalid("Only a MySQL database takes a character set");
    }
    let Some(name) = &e.charset else {
        return invalid("Choose a character set for the collation");
    };
    let Some(charset) = known.iter().find(|c| c.name == *name) else {
        return invalid(format!("The server has no character set named {name}"));
    };
    let mut clause = format!(" CHARACTER SET {name}");
    if let Some(collation) = &e.collation {
        if !charset.collations.contains(collation) {
            return invalid(format!("{collation} is not a collation of {name}"));
        }
        clause.push_str(&format!(" COLLATE {collation}"));
    }
    Ok(clause)
}

/// `CREATE SCHEMA`, which MySQL calls a database. `existing` are the schemas listed now;
/// `database_named` is whether the source names a database.
pub fn plan_create_schema(
    driver: Driver,
    name: &str,
    existing: &[String],
    database_named: bool,
    encoding: &Encoding,
    known: &[Charset],
) -> AppResult<Vec<Planned>> {
    let (what, label) = match driver {
        Driver::Postgres => ("SCHEMA", "CREATE SCHEMA"),
        Driver::Mysql if !database_named => ("DATABASE", "CREATE DATABASE"),
        Driver::Mysql => {
            return invalid(
                "This source names one database, so only that one is shown. Clear the database field to work with several.",
            );
        }
        Driver::Sqlite => return invalid("SQLite has no schemas"),
        Driver::Mongodb | Driver::Redis => return Err(crate::db::not_sql()),
    };
    check_name("Schema name", name)?;
    check_length(driver, name)?;
    if existing.iter().any(|e| same(driver, e, name)) {
        return invalid(format!("There is already a schema named {name}"));
    }
    Ok(vec![Planned {
        sql: format!(
            "CREATE {what} {}{}",
            q(driver, name),
            encoding_clause(driver, encoding, known)?
        ),
        label: label.into(),
        change: 0,
        no_transaction: false,
        guard: None,
        destructive: false,
    }])
}

/// `DROP SCHEMA`, or MySQL's `DROP DATABASE`. Only a listed schema can be dropped.
/// `cascade` is PostgreSQL's; MySQL always takes everything in the database.
pub fn plan_drop_schema(
    driver: Driver,
    name: &str,
    existing: &[String],
    database_named: bool,
    cascade: bool,
) -> AppResult<Vec<Planned>> {
    check_not_system(driver, name)?;
    let (label, tail) = match driver {
        Driver::Postgres if cascade => ("DROP SCHEMA", " CASCADE"),
        Driver::Postgres => ("DROP SCHEMA", ""),
        Driver::Mysql if !database_named => ("DROP DATABASE", ""),
        Driver::Mysql => {
            return invalid("This source names this database and would stop working without it");
        }
        Driver::Sqlite => return invalid("SQLite has no schemas"),
        Driver::Mongodb | Driver::Redis => return Err(crate::db::not_sql()),
    };
    if !existing.iter().any(|e| e == name) {
        return invalid(format!("There is no schema named {name}"));
    }
    Ok(vec![Planned {
        sql: format!("{label} {}{tail}", q(driver, name)),
        label: label.into(),
        change: 0,
        no_transaction: false,
        guard: None,
        destructive: true,
    }])
}

/// The statements that create `table.name` in `schema`. `existing` are the
/// tables already there, so a clash is reported before the database does.
pub fn plan_create_table(
    driver: Driver,
    schema: &str,
    t: &NewTable,
    existing: &[String],
) -> AppResult<Vec<Planned>> {
    if matches!(driver, Driver::Mongodb | Driver::Redis) {
        return Err(crate::db::not_sql());
    }
    check_not_system(driver, schema)?;
    check_name("Table name", &t.name)?;
    if existing.iter().any(|e| same(driver, e, &t.name)) {
        return invalid(format!("There is already a table named {}", t.name));
    }
    if t.columns.is_empty() {
        return invalid("A table needs at least one column");
    }
    if t.columns.len() > MAX_NEW_COLUMNS {
        return invalid(format!(
            "A table can have at most {MAX_NEW_COLUMNS} columns here"
        ));
    }
    let table_comment = comment_of("The table comment", &t.comment)?;
    if table_comment.is_some() && driver == Driver::Sqlite {
        return invalid("SQLite has no table comments");
    }

    let qt = qualified(driver, schema, &t.name);
    let mut lines: Vec<String> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    let mut pg_comments: Vec<String> = Vec::new();
    for (i, c) in t.columns.iter().enumerate() {
        check_name("Column name", &c.name)?;
        check_type(&c.data_type)?;
        if t.columns[..i]
            .iter()
            .any(|p| same(driver, &p.name, &c.name))
        {
            return invalid(format!("The column {} appears twice", c.name));
        }
        let default = c
            .default
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty());
        if let Some(d) = default {
            check_fragment("The default value", d)?;
        }
        let comment = comment_of("A column comment", &c.comment)?;
        if comment.is_some() && driver == Driver::Sqlite {
            return invalid("SQLite has no column comments");
        }
        if c.auto_increment {
            if driver != Driver::Mysql {
                return invalid(
                    "Auto increment is a MySQL option; use a serial type in PostgreSQL",
                );
            }
            if !(c.primary_key || c.unique) {
                return invalid(format!(
                    "{} is auto increment, so it must be a primary key or unique",
                    c.name
                ));
            }
            if default.is_some() {
                return invalid(format!(
                    "{} is auto increment and cannot have a default",
                    c.name
                ));
            }
        }
        let name = q(driver, &c.name);
        let mut line = format!("{name} {}", c.data_type.trim());
        if driver == Driver::Mysql {
            if c.not_null || c.primary_key {
                line.push_str(" NOT NULL");
            }
            if c.auto_increment {
                line.push_str(" AUTO_INCREMENT");
            }
            if let Some(d) = default {
                line.push_str(&format!(" DEFAULT {d}"));
            }
            if c.unique && !c.primary_key {
                line.push_str(" UNIQUE");
            }
            if let Some(text) = &comment {
                line.push_str(&format!(" COMMENT {}", literal(driver, text)));
            }
        } else {
            if let Some(d) = default {
                line.push_str(&format!(" DEFAULT {d}"));
            }
            if c.not_null || c.primary_key {
                line.push_str(" NOT NULL");
            }
            if c.unique && !c.primary_key {
                line.push_str(" UNIQUE");
            }
            if let Some(text) = &comment {
                pg_comments.push(format!(
                    "COMMENT ON COLUMN {qt}.{name} IS {}",
                    literal(driver, text)
                ));
            }
        }
        if c.primary_key {
            keys.push(name);
        }
        lines.push(line);
    }
    if !keys.is_empty() {
        lines.push(format!("PRIMARY KEY ({})", keys.join(", ")));
    }

    let mut create = format!("CREATE TABLE {qt} (\n  {}\n)", lines.join(",\n  "));
    if driver == Driver::Mysql
        && let Some(text) = &table_comment
    {
        create.push_str(&format!(" COMMENT = {}", literal(driver, text)));
    }
    let step = |sql: String, label: &str| Planned {
        sql,
        label: label.into(),
        change: 0,
        no_transaction: false,
        guard: None,
        destructive: false,
    };
    let mut out = vec![step(create, "CREATE TABLE")];
    if driver == Driver::Postgres {
        if let Some(text) = &table_comment {
            out.push(step(
                format!("COMMENT ON TABLE {qt} IS {}", literal(driver, text)),
                "COMMENT",
            ));
        }
        out.extend(pg_comments.into_iter().map(|s| step(s, "COMMENT")));
    }
    Ok(out)
}

#[cfg(test)]
#[path = "../../../tests/unit/db/change/create.rs"]
mod tests;
