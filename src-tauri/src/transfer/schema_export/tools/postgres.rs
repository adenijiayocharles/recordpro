//! PostgreSQL through `pg_dump`: a custom-format dump, its contents list cut
//! down to what was ticked, and `pg_restore` turning that into the script.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use tokio::process::Command;

use crate::connection::config::{ConnectionConfig, SslMode};
use crate::connection::tunnel::expand_home;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::postgres::psql_would_obey;
use crate::transfer::schema_export::tools::find::Tool;
use crate::transfer::schema_export::tools::run;
use crate::transfer::schema_export::{Contents, ExportRequest, ObjectKind};

/// The connection for libpq, or why these tools cannot make it as safely as
/// the app does.
pub fn env(
    config: &ConnectionConfig,
    password: Option<&str>,
    tunnel_port: Option<u16>,
    major: u32,
) -> Result<Vec<(String, String)>, String> {
    let mut env: Vec<(String, String)> = Vec::new();
    let mut set = |key: &str, value: &str| env.push((key.to_string(), value.to_string()));
    set("PGHOST", &config.host);
    set("PGPORT", &tunnel_port.unwrap_or(config.port).to_string());
    if tunnel_port.is_some() {
        // Certificates are still checked against PGHOST.
        set("PGHOSTADDR", "127.0.0.1");
    }
    if !config.user.is_empty() {
        set("PGUSER", &config.user);
    }
    let database = if config.database.is_empty() {
        &config.user
    } else {
        &config.database
    };
    set("PGDATABASE", database);
    if let Some(password) = password.filter(|p| !p.is_empty()) {
        set("PGPASSWORD", password);
    }
    set("PGCLIENTENCODING", "UTF8");
    set(
        "PGCONNECT_TIMEOUT",
        &config.advanced.connect_timeout_secs.max(2).to_string(),
    );
    let ssl = &config.ssl;
    let mode = if ssl.enabled {
        ssl.mode
    } else {
        SslMode::Disable
    };
    let ca = ssl.ca_cert.as_deref().filter(|c| !c.is_empty());
    set(
        "PGSSLMODE",
        match mode {
            SslMode::Disable => "disable",
            SslMode::Prefer => "prefer",
            SslMode::Require => "require",
            SslMode::VerifyCa => "verify-ca",
            SslMode::VerifyFull => "verify-full",
        },
    );
    if ssl.enabled && mode != SslMode::Disable {
        match ca {
            Some(ca) => set("PGSSLROOTCERT", &expand_home(ca).to_string_lossy()),
            None if mode == SslMode::VerifyFull && major >= 16 => set("PGSSLROOTCERT", "system"),
            None if matches!(mode, SslMode::VerifyCa | SslMode::VerifyFull) => {
                return Err("pg_dump needs a CA certificate file to verify this server".into());
            }
            None => {}
        }
        for (key, file) in [
            ("PGSSLCERT", &ssl.client_cert),
            ("PGSSLKEY", &ssl.client_key),
        ] {
            if let Some(file) = file.as_deref().filter(|f| !f.is_empty()) {
                set(key, &expand_home(file).to_string_lossy());
            }
        }
    }
    Ok(env)
}

struct Entry<'a> {
    id: u32,
    line: &'a str,
    kind: &'static str,
    depends: Vec<u32>,
}

/// Longer names first, so `TABLE DATA` is not read as `TABLE`.
const TYPES: [&str; 30] = [
    "MATERIALIZED VIEW DATA",
    "MATERIALIZED VIEW",
    "SEQUENCE OWNED BY",
    "SEQUENCE SET",
    "SEQUENCE",
    "TABLE DATA",
    "TABLE ATTACH",
    "TABLE",
    "FK CONSTRAINT",
    "CHECK CONSTRAINT",
    "CONSTRAINT",
    "DEFAULT ACL",
    "DEFAULT",
    "INDEX ATTACH",
    "INDEX",
    "TRIGGER",
    "RULE",
    "VIEW",
    "FUNCTION",
    "PROCEDURE",
    "AGGREGATE",
    "SHELL TYPE",
    "TYPE",
    "DOMAIN",
    "COMMENT",
    "ACL",
    "ROW SECURITY",
    "POLICY",
    "STATISTICS",
    "BLOBS",
];

/// Entries of `pg_restore -l -v`: `id; oid oid TYPE schema name owner`, each
/// followed by the ids it depends on.
fn entries(list: &str) -> Vec<Entry<'_>> {
    let mut found: Vec<Entry<'_>> = Vec::new();
    for line in list.lines() {
        if let Some(ids) = line.strip_prefix(";\tdepends on: ") {
            if let Some(last) = found.last_mut() {
                last.depends = ids
                    .split_whitespace()
                    .filter_map(|i| i.parse().ok())
                    .collect();
            }
            continue;
        }
        let Some((id, rest)) = line.split_once("; ") else {
            continue;
        };
        let Ok(id) = id.parse() else { continue };
        let described = rest.splitn(3, ' ').nth(2).unwrap_or_default();
        let kind = TYPES
            .iter()
            .find(|t| {
                described
                    .strip_prefix(**t)
                    .is_some_and(|r| r.starts_with(' '))
            })
            .copied()
            .unwrap_or("");
        found.push(Entry {
            id,
            line,
            kind,
            depends: Vec::new(),
        });
    }
    found
}

/// The listing with only the entries the script should have.
pub fn filter_list(list: &str, kinds: &BTreeSet<ObjectKind>, contents: Contents) -> String {
    let entries = entries(list);
    let kind_of: HashMap<u32, &str> = entries.iter().map(|e| (e.id, e.kind)).collect();
    let owned: HashSet<u32> = entries
        .iter()
        .filter(|e| e.kind == "SEQUENCE OWNED BY")
        .flat_map(|e| e.depends.iter().copied())
        .collect();
    let has = |kind| kinds.contains(&kind);
    let mut gone: HashSet<u32> = entries
        .iter()
        .filter(|e| {
            let wanted = match e.kind {
                "TABLE" | "TABLE DATA" => has(ObjectKind::Tables),
                "VIEW" => has(ObjectKind::Views),
                "MATERIALIZED VIEW" | "MATERIALIZED VIEW DATA" => {
                    has(ObjectKind::MaterializedViews)
                }
                "FUNCTION" | "PROCEDURE" | "AGGREGATE" => has(ObjectKind::Functions),
                "TYPE" | "SHELL TYPE" | "DOMAIN" => has(ObjectKind::Types),
                "TRIGGER" => has(ObjectKind::Triggers),
                // An identity column's sequence is part of its table.
                "SEQUENCE"
                    if !owned.contains(&e.id)
                        && e.depends.iter().any(|d| kind_of.get(d) == Some(&"TABLE")) =>
                {
                    has(ObjectKind::Tables)
                }
                "SEQUENCE" => has(ObjectKind::Sequences),
                "SEQUENCE OWNED BY" => has(ObjectKind::Sequences) && has(ObjectKind::Tables),
                // Every server already has it.
                _ => !e.line.contains(" SCHEMA - public "),
            };
            !wanted
        })
        .map(|e| e.id)
        .collect();
    // What belongs to something left out goes with it.
    loop {
        let more: Vec<u32> = entries
            .iter()
            .filter(|e| {
                matches!(
                    e.kind,
                    "COMMENT"
                        | "ACL"
                        | "DEFAULT"
                        | "CONSTRAINT"
                        | "FK CONSTRAINT"
                        | "CHECK CONSTRAINT"
                        | "INDEX"
                        | "INDEX ATTACH"
                        | "TABLE ATTACH"
                        | "TRIGGER"
                        | "RULE"
                        | "POLICY"
                        | "ROW SECURITY"
                        | "STATISTICS"
                        | "SEQUENCE OWNED BY"
                        | "SEQUENCE SET"
                        | "TABLE DATA"
                        | "MATERIALIZED VIEW DATA"
                ) && !gone.contains(&e.id)
                    && e.depends.iter().any(|d| gone.contains(d))
            })
            .map(|e| e.id)
            .collect();
        if more.is_empty() {
            break;
        }
        gone.extend(more);
    }
    entries
        .iter()
        .filter(|e| !gone.contains(&e.id))
        .filter(|e| match contents {
            Contents::StructureAndData => true,
            Contents::Structure => !matches!(
                e.kind,
                "TABLE DATA" | "SEQUENCE SET" | "MATERIALIZED VIEW DATA" | "BLOBS"
            ),
            Contents::Data => matches!(e.kind, "TABLE DATA" | "SEQUENCE SET"),
        })
        .map(|e| format!("{}\n", e.line))
        .collect()
}

fn command(tool: &Path, env: &[(String, String)]) -> Command {
    let mut command = run::command(tool, &["PG"]);
    command.envs(env.iter().map(|(k, v)| (k, v)));
    command
}

/// Follows the script for `\restrict key` before any statement and the matching
/// `\unrestrict` after the last.
#[derive(Default)]
struct Guard {
    key: Option<String>,
    closed: bool,
    open_text: bool,
}

impl Guard {
    fn read(&mut self, line: &str) {
        let line = line.trim_end();
        let blank = line.is_empty() || line.starts_with("--");
        match &self.key {
            None => match line.strip_prefix("\\restrict ") {
                Some(key) => self.key = Some(key.to_string()),
                None => self.open_text |= !blank,
            },
            Some(key) if line.strip_prefix("\\unrestrict ") == Some(key.as_str()) => {
                self.closed = true
            }
            Some(_) => {
                if self.closed && !blank {
                    self.open_text = true;
                }
            }
        }
    }

    fn held(&self) -> bool {
        self.closed && !self.open_text
    }
}

/// The statements that stop definer functions running as whoever loads them.
fn invoker_lines(definers: &[String]) -> AppResult<String> {
    definers
        .iter()
        .map(|signature| {
            let line = format!("ALTER ROUTINE {signature} SECURITY INVOKER;\n");
            if psql_would_obey(&line) {
                return Err(AppError::Invalid(format!(
                    "psql would run part of the name of {signature} as its own command, so it was not exported"
                )));
            }
            Ok(line)
        })
        .collect()
}

/// `tools` are `pg_dump` and `pg_restore`; `env` comes from [`env`]. `notes`
/// are what the script cannot rebuild; `definers` are the signatures of security
/// definer functions, to run as their caller when owners are not exported.
pub async fn export(
    tools: (&Tool, &Tool),
    env: &[(String, String)],
    req: &ExportRequest,
    out: &mut Output,
    notes: &[String],
    definers: &[String],
) -> AppResult<()> {
    let (dump, restore) = tools;
    out.check_cancelled()?;
    // The dump holds the data, so only this account may look in the folder.
    let dir = tempfile::Builder::new().prefix("rp-dump-").tempdir()?;
    // Removed on quit too, when nothing is dropped.
    let _listed = crate::cleanup::LEFT.add(crate::cleanup::Left::Path(dir.path().into()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
    }
    let (archive, listing) = (dir.path().join("dump"), dir.path().join("list"));

    out.object("Reading the database with pg_dump");
    let mut pg_dump = command(&dump.path, env);
    // A pattern in double quotes names exactly that schema.
    pg_dump
        .args(["--format=custom", "--no-password", "--schema"])
        .arg(format!("\"{}\"", req.schema.replace('"', "\"\"")));
    if !req.wants(ObjectKind::Grants) {
        pg_dump.args(["--no-owner", "--no-privileges"]);
    }
    if req.contents == Contents::Structure {
        pg_dump.arg("--schema-only");
    }
    pg_dump.arg("--file").arg(&archive);
    run::start(pg_dump, "pg_dump")?.finish(out).await?;

    let mut list = command(&restore.path, env);
    list.args(["--list", "--verbose"]).arg(&archive);
    let list = run::start(list, "pg_restore")?.read(out).await?;
    std::fs::write(&listing, filter_list(&list, &req.kinds, req.contents))?;

    out.write(&format!(
        "-- RecordPro schema export (PostgreSQL, made with pg_dump {}). Load with psql.\n",
        dump.major
    ))?;
    for note in notes {
        out.write(&format!(
            "-- Not included: {}\n",
            note.replace(['\r', '\n'], " ")
        ))?;
    }

    out.object("Writing the script");
    let mut script = command(&restore.path, env);
    script.arg("--use-list").arg(&listing);
    if !req.wants(ObjectKind::Grants) {
        script.args(["--no-owner", "--no-privileges"]);
    }
    script.args(["--file", "-"]).arg(&archive);
    // A patched pg_restore fences the script so psql runs no command found in
    // it. An older one does not, and its script is not passed on.
    let mut guard = Guard::default();
    run::start(script, "pg_restore")?
        .copy(out, |line| {
            guard.read(line);
            line.to_string()
        })
        .await?;
    if !guard.held() {
        return Err(AppError::Invalid(
            "This pg_restore is too old to protect the script from commands hidden in names or bodies. Update it, or use the built-in exporter.".into(),
        ));
    }
    if !req.wants(ObjectKind::Grants)
        && req.contents != Contents::Data
        && req.wants(ObjectKind::Functions)
    {
        out.write(&invoker_lines(definers)?)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/transfer/schema_export/tools/postgres.rs"]
mod tests;
