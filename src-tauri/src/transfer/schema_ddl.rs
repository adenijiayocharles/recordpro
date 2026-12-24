//! One schema's structure as a script that builds it again. No rows are read.

use crate::db::detail::DdlOptions;
use crate::db::drivers::{mysql, postgres};
use crate::db::{Db, TableKind};
use crate::error::{AppError, AppResult};

const HEADER: &str = "-- Structure only: tables, views and their indexes and keys. No rows.\n\
-- Not included: custom types, sequences, functions, triggers, grants, partitioning.\n";

pub async fn schema_ddl(db: &Db, schema: &str) -> AppResult<String> {
    let all = db.schema().await?;
    let found = all
        .schemas
        .into_iter()
        .find(|s| s.name == schema)
        .ok_or_else(|| AppError::Invalid(format!("There is no schema named {schema}")))?;
    let options = DdlOptions {
        fk_last: true,
        ..DdlOptions::default()
    };

    let mut tables = Vec::new();
    let mut foreign_keys = String::new();
    let mut views = Vec::new();
    for t in &found.tables {
        let (create, keys, rest) = match db {
            Db::Postgres(pool) => {
                let p = crate::db::detail::postgres::table_ddl_parts(pool, schema, &t.name, options)
                    .await?;
                (p.create, p.foreign_keys, p.rest)
            }
            _ => (
                db.table_ddl(schema, &t.name, options).await?,
                String::new(),
                String::new(),
            ),
        };
        foreign_keys.push_str(&keys);
        let text = create + &rest;
        match t.kind {
            TableKind::Table => tables.push(text),
            TableKind::View => views.push((t.name.clone(), text)),
        }
    }

    let mut out = format!("{HEADER}\n");
    match db {
        Db::Postgres(_) => out.push_str(&format!(
            "CREATE SCHEMA IF NOT EXISTS {};\n\n",
            postgres::quote_ident(schema)
        )),
        // Tables may come before the ones their keys point at.
        Db::MySql(_) => out.push_str(&format!(
            "CREATE DATABASE IF NOT EXISTS {};\nSET FOREIGN_KEY_CHECKS = 0;\n\n",
            mysql::quote_ident(schema)
        )),
        _ => {}
    }
    for text in tables {
        out.push_str(&text);
        out.push('\n');
    }
    out.push_str(&foreign_keys);
    for (_, text) in in_dependency_order(views) {
        out.push('\n');
        out.push_str(&text);
    }
    if matches!(db, Db::MySql(_)) {
        out.push_str("\nSET FOREIGN_KEY_CHECKS = 1;\n");
    }
    Ok(out)
}

/// Whether `word` appears in `text` as a whole name, not inside a longer one.
fn mentions(text: &str, word: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    text.match_indices(word).any(|(i, _)| {
        !text[..i].chars().next_back().is_some_and(part)
            && !text[i + word.len()..].chars().next().is_some_and(part)
    })
}

/// Views so that each comes after the views its definition mentions. A false
/// mention only changes the order; views that seem to read each other keep theirs.
fn in_dependency_order(mut left: Vec<(String, String)>) -> Vec<(String, String)> {
    let mut done = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let ready = left.iter().position(|(name, text)| {
            !left
                .iter()
                .any(|(other, _)| other != name && mentions(text, other))
        });
        done.push(left.remove(ready.unwrap_or(0)));
    }
    done
}

#[cfg(test)]
#[path = "../../tests/unit/transfer/schema_ddl.rs"]
mod tests;
