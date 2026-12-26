//! PostgreSQL through `pg_dump`: a custom-format dump, its contents list cut
//! down to what was ticked, and `pg_restore` turning that into the script.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};

use crate::connection::config::{ConnectionConfig, SslMode};
use crate::connection::tunnel::expand_home;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::tools::find::Tool;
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
    let database = if config.database.is_empty() { &config.user } else { &config.database };
    set("PGDATABASE", database);
    if let Some(password) = password.filter(|p| !p.is_empty()) {
        set("PGPASSWORD", password);
    }
    set("PGCLIENTENCODING", "UTF8");
    set("PGCONNECT_TIMEOUT", &config.advanced.connect_timeout_secs.max(2).to_string());
    let ssl = &config.ssl;
    let mode = if ssl.enabled { ssl.mode } else { SslMode::Disable };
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
        for (key, file) in [("PGSSLCERT", &ssl.client_cert), ("PGSSLKEY", &ssl.client_key)] {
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
    "MATERIALIZED VIEW DATA", "MATERIALIZED VIEW", "SEQUENCE OWNED BY", "SEQUENCE SET", "SEQUENCE",
    "TABLE DATA", "TABLE ATTACH", "TABLE", "FK CONSTRAINT", "CHECK CONSTRAINT", "CONSTRAINT",
    "DEFAULT ACL", "DEFAULT", "INDEX ATTACH", "INDEX", "TRIGGER", "RULE", "VIEW", "FUNCTION",
    "PROCEDURE", "AGGREGATE", "SHELL TYPE", "TYPE", "DOMAIN", "COMMENT", "ACL", "ROW SECURITY",
    "POLICY", "STATISTICS", "BLOBS",
];

/// Entries of `pg_restore -l -v`: `id; oid oid TYPE schema name owner`, each
/// followed by the ids it depends on.
fn entries(list: &str) -> Vec<Entry<'_>> {
    let mut found: Vec<Entry<'_>> = Vec::new();
    for line in list.lines() {
        if let Some(ids) = line.strip_prefix(";\tdepends on: ") {
            if let Some(last) = found.last_mut() {
                last.depends = ids.split_whitespace().filter_map(|i| i.parse().ok()).collect();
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
            .find(|t| described.strip_prefix(**t).is_some_and(|r| r.starts_with(' ')))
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
                "MATERIALIZED VIEW" | "MATERIALIZED VIEW DATA" => has(ObjectKind::MaterializedViews),
                "FUNCTION" | "PROCEDURE" | "AGGREGATE" => has(ObjectKind::Functions),
                "TYPE" | "SHELL TYPE" | "DOMAIN" => has(ObjectKind::Types),
                "TRIGGER" => has(ObjectKind::Triggers),
                // An identity column's sequence is part of its table.
                "SEQUENCE" if !owned.contains(&e.id) && e.depends.iter().any(|d| kind_of.get(d) == Some(&"TABLE")) => {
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
                    "COMMENT" | "ACL" | "DEFAULT" | "CONSTRAINT" | "FK CONSTRAINT" | "CHECK CONSTRAINT" | "INDEX"
                        | "INDEX ATTACH" | "TABLE ATTACH" | "TRIGGER" | "RULE" | "POLICY" | "ROW SECURITY"
                        | "STATISTICS" | "SEQUENCE OWNED BY" | "SEQUENCE SET" | "TABLE DATA" | "MATERIALIZED VIEW DATA"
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
            Contents::Structure => !matches!(e.kind, "TABLE DATA" | "SEQUENCE SET" | "MATERIALIZED VIEW DATA" | "BLOBS"),
            Contents::Data => matches!(e.kind, "TABLE DATA" | "SEQUENCE SET"),
        })
        .map(|e| format!("{}\n", e.line))
        .collect()
}

/// A tool to run with only the connection given here, never whatever `PG…`
/// settings the app itself was started with.
fn command(tool: &Path, env: &[(String, String)]) -> Command {
    let mut command = Command::new(tool);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("PG") {
            command.env_remove(key);
        }
    }
    command
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Cancelling drops the child, which must stop it.
        .kill_on_drop(true);
    command
}

fn start(mut command: Command, name: &str) -> AppResult<(Child, tokio::task::JoinHandle<String>)> {
    let mut child = command
        .spawn()
        .map_err(|e| AppError::Invalid(format!("Could not start {name}: {e}")))?;
    let stderr = child.stderr.take();
    // Read as it runs: a full pipe would stall the tool.
    let errors = tokio::spawn(async move {
        let mut said = Vec::new();
        if let Some(mut pipe) = stderr {
            let _ = pipe.read_to_end(&mut said).await;
        }
        let said = String::from_utf8_lossy(&said).into_owned();
        let from = said.len().saturating_sub(2000);
        said[said.ceil_char_boundary(from)..].trim().to_string()
    });
    Ok((child, errors))
}

const CHECK_EVERY: Duration = Duration::from_millis(100);

/// Wait for a tool to end, stopping it if the export is cancelled.
async fn finish(
    name: &str,
    mut child: Child,
    errors: tokio::task::JoinHandle<String>,
    out: &Output,
) -> AppResult<()> {
    let status = loop {
        out.check_cancelled()?;
        if let Ok(status) = tokio::time::timeout(CHECK_EVERY, child.wait()).await {
            break status?;
        }
    };
    if status.success() {
        return Ok(());
    }
    let said = errors.await.unwrap_or_default();
    Err(AppError::Invalid(format!("{name} failed: {said}")))
}

/// Everything a tool printed, for the listing.
async fn read(name: &str, command: Command, out: &Output) -> AppResult<String> {
    let (mut child, errors) = start(command, name)?;
    let mut stdout = child.stdout.take();
    let reading = tokio::spawn(async move {
        let mut text = Vec::new();
        if let Some(pipe) = stdout.as_mut() {
            pipe.read_to_end(&mut text).await?;
        }
        Ok::<_, std::io::Error>(text)
    });
    finish(name, child, errors, out).await?;
    let text = reading.await.map_err(|e| AppError::Invalid(e.to_string()))??;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// `tools` are `pg_dump` and `pg_restore`; `env` comes from [`env`]. `notes`
/// are what the script cannot rebuild, and `epilogue` ends it.
pub async fn export(
    tools: (&Tool, &Tool),
    env: &[(String, String)],
    req: &ExportRequest,
    out: &mut Output,
    notes: &[String],
    epilogue: &str,
) -> AppResult<()> {
    let (dump, restore) = tools;
    out.check_cancelled()?;
    // The dump holds the data, so only this account may look in the folder.
    let dir = tempfile::Builder::new().prefix("rp-dump-").tempdir()?;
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
    let (child, errors) = start(pg_dump, "pg_dump")?;
    finish("pg_dump", child, errors, out).await?;

    let mut list = command(&restore.path, env);
    list.args(["--list", "--verbose"]).arg(&archive);
    let list = read("pg_restore", list, out).await?;
    std::fs::write(&listing, filter_list(&list, &req.kinds, req.contents))?;

    out.write(&format!(
        "-- RecordPro schema export (PostgreSQL, made with pg_dump {}). Load with psql.\n",
        dump.major
    ))?;
    for note in notes {
        out.write(&format!("-- Not included: {}\n", note.replace(['\r', '\n'], " ")))?;
    }

    out.object("Writing the script");
    let mut script = command(&restore.path, env);
    script.arg("--use-list").arg(&listing);
    if !req.wants(ObjectKind::Grants) {
        script.args(["--no-owner", "--no-privileges"]);
    }
    script.args(["--file", "-"]).arg(&archive);
    let (mut child, errors) = start(script, "pg_restore")?;
    let Some(stdout) = child.stdout.take() else {
        return Err(AppError::Invalid("pg_restore gave no output".into()));
    };
    let mut stdout = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        out.check_cancelled()?;
        // What a timed-out read already took stays in `line`.
        let Ok(read) = tokio::time::timeout(CHECK_EVERY, stdout.read_until(b'\n', &mut line)).await else {
            continue;
        };
        read?;
        if line.is_empty() {
            break;
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| AppError::Invalid("The database holds text that is not UTF-8".into()))?;
        out.write(text)?;
        line.clear();
    }
    finish("pg_restore", child, errors, out).await?;
    out.write(epilogue)
}

#[cfg(test)]
#[path = "../../../../tests/unit/transfer/schema_export/tools/postgres.rs"]
mod tests;
