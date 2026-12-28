//! MySQL and MariaDB through `mysqldump`.

use std::io::Write;
use std::path::Path;

use crate::connection::config::{ConnectionConfig, SslMode};
use crate::connection::tunnel::expand_home;
use crate::db::drivers::mysql::quote_ident;
use crate::error::{AppError, AppResult};
use crate::transfer::schema_export::mysql::strip_definer;
use crate::transfer::schema_export::output::Output;
use crate::transfer::schema_export::tools::find::Tool;
use crate::transfer::schema_export::tools::run;
use crate::transfer::schema_export::{Contents, ExportRequest, ObjectKind};

/// The options, or why this tool cannot connect as safely as the app does. The
/// password is in `option_file`, never here.
pub fn args(
    config: &ConnectionConfig,
    option_file: &Path,
    req: &ExportRequest,
    views: &[String],
    tables: &[String],
    tool: &Tool,
    tunnel_port: Option<u16>,
) -> Result<Vec<String>, String> {
    // It has to come first. Only this file is read, so the user's own option
    // files cannot change where or how it connects.
    let mut args = vec![format!("--defaults-file={}", option_file.display())];
    let mut flag = |f: &str| args.push(f.to_string());
    let (host, port) = match tunnel_port {
        Some(port) => ("127.0.0.1", port),
        None => (config.host.as_str(), config.port),
    };
    flag("--protocol=TCP");
    flag(&format!("--host={host}"));
    flag(&format!("--port={port}"));
    if !config.user.is_empty() {
        flag(&format!("--user={}", config.user));
    }

    let ssl = &config.ssl;
    let mode = if ssl.enabled {
        ssl.mode
    } else {
        SslMode::Disable
    };
    let ca = ssl.ca_cert.as_deref().filter(|c| !c.is_empty());
    let verifies = matches!(mode, SslMode::VerifyCa | SslMode::VerifyFull);
    if verifies && ca.is_none() {
        return Err("mysqldump needs a CA certificate file to verify this server".into());
    }
    // MariaDB's check includes the name, whichever of the two was asked for.
    if tunnel_port.is_some() && (mode == SslMode::VerifyFull || (verifies && tool.mariadb)) {
        return Err("mysqldump cannot check the server's name through an SSH tunnel".into());
    }
    if tool.mariadb {
        match mode {
            SslMode::Disable => flag("--skip-ssl"),
            SslMode::Prefer => {
                flag("--ssl");
                flag("--skip-ssl-verify-server-cert");
            }
            SslMode::Require => {
                return Err("MariaDB's mysqldump cannot insist on an encrypted connection".into());
            }
            SslMode::VerifyCa | SslMode::VerifyFull => flag("--ssl-verify-server-cert"),
        }
    } else {
        flag(match mode {
            SslMode::Disable => "--ssl-mode=DISABLED",
            SslMode::Prefer => "--ssl-mode=PREFERRED",
            SslMode::Require => "--ssl-mode=REQUIRED",
            SslMode::VerifyCa => "--ssl-mode=VERIFY_CA",
            SslMode::VerifyFull => "--ssl-mode=VERIFY_IDENTITY",
        });
        // As the app does, to log in where the connection is not encrypted.
        if matches!(mode, SslMode::Disable | SslMode::Prefer) {
            flag("--get-server-public-key");
        }
        if tool.major >= 8 {
            flag("--column-statistics=0");
        }
        flag("--set-gtid-purged=OFF");
    }
    if mode != SslMode::Disable {
        for (name, file) in [
            ("ssl-ca", &ssl.ca_cert),
            ("ssl-cert", &ssl.client_cert),
            ("ssl-key", &ssl.client_key),
        ] {
            if let Some(file) = file.as_deref().filter(|f| !f.is_empty()) {
                flag(&format!("--{name}={}", expand_home(file).to_string_lossy()));
            }
        }
    }

    for f in [
        "--default-character-set=utf8mb4",
        "--single-transaction",
        "--hex-blob",
        "--no-tablespaces",
        "--skip-add-drop-table",
        "--skip-comments",
    ] {
        flag(f);
    }
    let with_tables = req.wants(ObjectKind::Tables);
    let structure = req.contents != Contents::Data;
    let with_views = structure && req.wants(ObjectKind::Views);
    if !structure {
        flag("--no-create-info");
    }
    if req.contents == Contents::Structure {
        flag("--no-data");
    }
    for (wanted, names) in [(with_tables, tables), (with_views, views)] {
        if !wanted {
            for name in names {
                flag(&format!("--ignore-table={}.{name}", req.schema));
            }
        }
    }
    let triggers = structure && with_tables && req.wants(ObjectKind::Triggers);
    flag(if triggers {
        "--triggers"
    } else {
        "--skip-triggers"
    });
    if structure && req.wants(ObjectKind::Functions) {
        flag("--routines");
    }
    if structure && req.wants(ObjectKind::Events) {
        flag("--events");
    }
    // Given as a database, mysqldump writes routines before the views that call
    // them. It would also create and drop it, so creating is left to the script.
    for f in ["--databases", "--no-create-db", "--"] {
        flag(f);
    }
    flag(&req.schema);
    Ok(args)
}

/// An option file holding the password, so it is on no command line.
pub fn option_file(password: &str) -> String {
    if password.is_empty() {
        return "[client]\n".into();
    }
    let escaped = password
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r");
    format!("[client]\npassword=\"{escaped}\"\n")
}

/// Take the account out of a line that declares who an object runs as. Rows and
/// the bodies of routines are left alone.
fn without_definer(line: &str) -> String {
    if !(line.starts_with("CREATE DEFINER=") || line.starts_with("/*!")) {
        return line.to_string();
    }
    strip_definer(line).replacen("SQL SECURITY DEFINER", "SQL SECURITY INVOKER", 1)
}

pub struct Connection<'a> {
    pub config: &'a ConnectionConfig,
    pub password: Option<&'a str>,
    pub tunnel_port: Option<u16>,
}

/// `mysqldump` with nothing of this account's own settings: the login file
/// would override how the data source connects.
fn process(tool: &Path, args: &[String]) -> tokio::process::Command {
    let mut command = run::command(tool, &["MYSQL", "MARIADB"]);
    command.args(args).env("MYSQL_TEST_LOGIN_FILE", "/dev/null");
    command
}

/// `names` are the database's views and tables; `create` is its
/// `CREATE DATABASE IF NOT EXISTS`; `notes` are what the script cannot rebuild;
/// `routines` are `(PROCEDURE or FUNCTION, name)`, to run as their caller when
/// their definer is taken out.
#[allow(clippy::too_many_arguments)]
pub async fn export(
    tool: &Tool,
    connection: &Connection<'_>,
    req: &ExportRequest,
    names: (&[String], &[String]),
    create: &str,
    notes: &[String],
    routines: &[(String, String)],
    out: &mut Output,
) -> AppResult<()> {
    out.check_cancelled()?;
    let dir = tempfile::Builder::new().prefix("rp-dump-").tempdir()?;
    // Removed on quit too, when nothing is dropped.
    let _listed = crate::cleanup::LEFT.add(crate::cleanup::Left::Path(dir.path().into()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
    }
    let options = dir.path().join("options.cnf");
    let mut file = std::fs::OpenOptions::new();
    file.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        file.mode(0o600);
    }
    file.open(&options)?
        .write_all(option_file(connection.password.unwrap_or_default()).as_bytes())?;
    let (views, tables) = names;
    let args = args(
        connection.config,
        &options,
        req,
        views,
        tables,
        tool,
        connection.tunnel_port,
    )
    .map_err(AppError::Invalid)?;

    let grants = req.wants(ObjectKind::Grants);
    let name = if tool.mariadb {
        "MariaDB's mysqldump"
    } else {
        "mysqldump"
    };
    out.write(&format!(
        "-- RecordPro schema export (MySQL, made with {name} {}). Load with: mysql --binary-mode < this-file\n",
        tool.major
    ))?;
    for note in notes {
        out.write(&format!(
            "-- Not included: {}\n",
            note.replace(['\r', '\n'], " ")
        ))?;
    }
    if req.contents != Contents::Data && !grants {
        out.write("-- Warning: triggers and events run as the account that loads this script; views and routines run as their caller.\n")?;
    }
    out.write("\n")?;
    if req.contents != Contents::Data {
        out.write(&format!("{create};\n"))?;
    }
    out.write(&format!("USE {};\n\n", quote_ident(&req.schema)))?;

    out.object("Writing the script with mysqldump");
    let command = process(&tool.path, &args);
    run::start(command, "mysqldump")?
        .copy(out, |line| {
            if grants {
                line.to_string()
            } else {
                without_definer(line)
            }
        })
        .await?;
    if !grants && req.contents != Contents::Data && req.wants(ObjectKind::Functions) {
        for (kind, name) in routines {
            let kind = if kind == "PROCEDURE" {
                "PROCEDURE"
            } else {
                "FUNCTION"
            };
            out.write(&format!(
                "ALTER {kind} {} SQL SECURITY INVOKER;\n",
                quote_ident(name)
            ))?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/transfer/schema_export/tools/mysql.rs"]
mod tests;
